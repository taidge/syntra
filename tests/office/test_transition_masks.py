"""Recheck the exported decks and the spatial classifier without a desktop."""
from copy import deepcopy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"e2e/tests"))
import transition_masks as masks


def stripes():
    # Reveal one complete row above and below the centre per step.
    def grid(count):
        rows = []
        for y in range(36):
            color = "b" if 18-count <= y < 18+count else "r"
            rows.append(color*30 + "wwww" + color*30)
        return "".join(rows)
    frames = [dict(seconds=.05+i*1.6/18, row=grid(i)) for i in range(19)]
    frames.append(dict(seconds=2.5, row=grid(18)))
    return dict(reader="LibreOffice Impress", initial=grid(0), frames=frames, final_slide=2)


def scanlines(horizontal, comb=False, seed=31):
    from random import Random
    record = stripes()
    frames = record["frames"] = []
    marks = list(range(36 if horizontal else 64))
    Random(seed).shuffle(marks)
    for step in range(65):
        grid = []
        for j in range(36):
            for i in range(64):
                if comb:
                    # Four alternately translated strips, each one quarter
                    # of the slide. Compute marker position in slide space.
                    move = step if horizontal else round(step*36/64)
                    if (j//9 if horizontal else i//16) % 2:
                        move = -move
                    x, y = (i-move,j) if horizontal else (i,j-move)
                    blue = not (0 <= x < 64 and 0 <= y < 36)
                else:
                    x = i
                    blue = marks[j if horizontal else i] < step*len(marks)/64
                grid.append("w" if 30 <= x%64 < 34 else "b" if blue else "r")
        frames.append(dict(seconds=.05+.025*step, row="".join(grid)))
    frames.append(dict(seconds=2.5, row=frames[-1]["row"]))
    return record


class MaskTests(unittest.TestCase):
    def test_session_requires_all_closes_and_clean_exit(self):
        from run_checks import verify_playback_session
        cases = {"strips_rd": "a"*64, "strips_lu": "b"*64}
        events = [dict(stage="connected", cases=list(cases), windowed=False)]
        for name, digest in cases.items():
            events.extend([dict(stage="closing", case=name),
                           dict(stage="closed", case=name, evidence_sha256=digest)])
        events.extend([dict(stage="shutdown"), dict(stage="accepted"), dict(stage="reaped")])
        for i, event in enumerate(events):
            done = event["stage"] == "reaped"
            event.update(sample="playback", elapsed_ms=i, launcher=1, members=[] if done else [1,2],
                         status=0 if done else None, code=0 if done else 259,
                         children=[dict(pid=2, name="soffice.bin", code=0 if done else 259, signalled=done)])
        verify_playback_session(events, cases)
        with self.assertRaisesRegex(ValueError, "mode"):
            verify_playback_session(events, cases, windowed=True)
        events[0]["windowed"] = True
        verify_playback_session(events, cases, windowed=True)
        events[0]["windowed"] = False
        for index, change in [(0, dict(windowed=True)), (0, dict(cases=["strips_rd"])), (1, dict(launcher=3)),
                              (2, dict(case="strips_lu")), (2, dict(evidence_sha256="b"*64)),
                              (3, dict(status=1)), (5, dict(error="disconnected")),
                              (-1, dict(members=[2])), (-1, dict(status=1))]:
            broken = deepcopy(events)
            broken[index].update(change)
            with self.subTest(index=index, change=change), self.assertRaises(ValueError):
                verify_playback_session(broken, cases)
        for i in range(len(events)):
            with self.subTest(removed=i), self.assertRaises(ValueError):
                verify_playback_session(events[:i]+events[i+1:], cases)

    def test_black_is_a_difference_only_for_impress(self):
        # Independent integer arithmetic. A cell is inside the diamond
        # when its x and y distances from the centre fit the radius.
        record = stripes()
        frames = record["frames"] = []
        for step in range(33):
            grid = []
            for j in range(36):
                for i in range(64):
                    inside = 9*abs(2*i-63) + 16*abs(2*j-35) <= 36*step
                    grid.append(("w" if 30 <= i < 34 else "b") if inside else "k")
            frames.append(dict(seconds=.55+.05*step, row="".join(grid)))
        frames.append(dict(seconds=2.5, row=frames[-1]["row"]))
        result = masks.evaluate(record, "diamond")
        self.assertEqual(result["result"], "black_instead_of_outgoing")
        self.assertAlmostEqual(result["first_black"], .55)
        record["reader"] = "Microsoft PowerPoint"
        with self.assertRaises(AssertionError):
            masks.evaluate(record, "diamond")
        record["reader"] = "LibreOffice Impress"
        frames[10]["row"] = frames[10]["row"].replace("k","?",1)
        with self.assertRaisesRegex(AssertionError, "invalid diamond colors"):
            masks.evaluate(record, "diamond")

    def test_blinds_resolve_subgrid_offsets(self):
        # Six 60-pixel slats. Only two of the six leading edges cross a
        # sampled row at 25 pixels, a 2/36 error on the coarse grid.
        record = stripes()
        frames = record["frames"] = []
        for step in range(61):
            def pixel(x, y):
                if 300 <= x < 340:
                    return 0xffffff
                lead = int(step == 25 and y//60 in (3,4))
                return 0xff0000 if y%60 < step+lead else 0xff

            f = dict(seconds=.05+step*1.6/60)
            f["row"] = masks.sample(pixel,320,180,640,"blinds_horz",f)
            frames.append(f)
        frames.append(dict(frames[-1], seconds=2.5))
        result = masks.evaluate(record,"blinds_horz")
        self.assertEqual(result["result"],"passed")
        self.assertAlmostEqual(result["max_error"],2/36)
        self.assertEqual(result["max_spread_px"],1)
        self.assertAlmostEqual(result["duration"],1.6,places=3)
        for control in ("missing_scan","broken_slats","lost_color","swapped_cells"):
            broken = deepcopy(record)
            masks.corrupt(broken,control)
            with self.subTest(control=control), self.assertRaises(AssertionError):
                masks.evaluate(broken,"blinds_horz")
        # Change another native pixel without touching the grid.
        frame = frames[25]
        y = 3*60+26
        frame["scan"] = frame["scan"][:y]+"b"+frame["scan"][y+1:]
        with self.assertRaisesRegex(AssertionError,"uneven blinds"):
            masks.evaluate(record,"blinds_horz")

    def test_diamond_requires_black_and_white_neighbors(self):
        # Marker edge in the upper left quadrant, two physical pixels
        # between the centre sample and each of its four neighbours.
        def pixel(x,y):
            if (x,y) == (315,105):
                return 0x636363
            if (x,y) in ((317,105),(315,107)):
                return 0xffffff
            return 0

        frame = {}
        frame["row"] = masks.sample(pixel,320,180,640,"diamond",frame)
        end = stripes()["frames"][-1]["row"]
        self.assertEqual(masks.diamond_edges(frame,end),1)
        for control in ("lost_edge","wrong_neighbor"):
            broken = deepcopy(frame)
            masks.corrupt(dict(frames=[broken]),control)
            with self.subTest(control=control), self.assertRaises(AssertionError):
                masks.diamond_edges(broken,end)
        for invalid in (0xffffffff,0x636362,0x00ff00):
            frame["edges"][0][1] = invalid
            with self.subTest(rgb=invalid), self.assertRaises(AssertionError):
                masks.diamond_edges(frame,end)

    def test_four_boxes_are_never_a_plus(self):
        record = stripes()
        frames = record["frames"] = []
        for step in range(33):
            grid = []
            for j in range(36):
                for i in range(64):
                    inside = abs(2*(i%32)-31) <= step and 16*abs(2*(j%18)-17) <= 9*step
                    grid.append("w" if 30 <= i < 34 else "b" if inside else "r")
            frames.append(dict(seconds=.05+.05*step, row="".join(grid)))
        frames.append(dict(seconds=2.5, row=frames[-1]["row"]))
        self.assertEqual(masks.evaluate(record,"plus")["result"], "four_boxes_instead_of_plus")
        broken = deepcopy(record)
        upper = ("b"*30+"wwww"+"r"*30)*18
        broken["frames"].insert(-1, dict(seconds=1.68,row=upper+frames[-1]["row"][len(upper):]))
        result = masks.evaluate(broken,"plus")
        self.assertEqual(result["result"],"last_frame_reverted")
        self.assertEqual(result["shape"],"four_boxes")
        self.assertEqual(result["reversal"]["blue"],1620)
        broken.update(result)
        masks.corrupt(broken,"repeated_reversal")
        with self.assertRaises(AssertionError):
            masks.evaluate(broken,"plus")
        record["reader"] = "Microsoft PowerPoint"
        with self.assertRaisesRegex(AssertionError, "wrong geometry"):
            masks.evaluate(record,"plus")

    def test_checker_tail_requires_one_exact_frame(self):
        record = stripes()
        frames = record["frames"] = []
        # The rows alternate between a half-tile and a full-tile offset.
        bands = [4,3,4,3,4,4,3,4,3,4]
        partial = ""
        for band,h in enumerate(bands):
            width = 6 if band%2 == 0 else 13
            partial += ("b"*width+"r"*(30-width)+"wwww"+"r"*30)*h
        for step in range(33):
            grid = ""
            for band,h in enumerate(bands):
                line = ""
                for x in range(64):
                    pos = ((2*x+1)*5 + (64 if band%2 == 0 else 0)) % 128
                    line += "w" if 30 <= x < 34 else "b" if pos < 4*step else "r"
                grid += line*h
            frames.append(dict(seconds=.05+.05*step,row=grid))
        frames.extend([dict(seconds=1.68,row=partial),dict(seconds=1.72,row=grid),
                       dict(seconds=2.5,row=grid)])
        result = masks.evaluate(record,"checker_horz")
        self.assertEqual(result["result"],"last_frame_reverted")
        self.assertEqual(result["reversal"]["blue"],342)
        frames[-3]["row"] = partial.replace("b","r",1)
        with self.assertRaisesRegex(AssertionError,"blue cell reverted"):
            masks.evaluate(record,"checker_horz")

    def test_axis_direction_and_geometry(self):
        record = stripes()
        result = masks.evaluate(record, "split_horz_out")
        self.assertAlmostEqual(result["duration"], 1.6)
        self.assertEqual(result["max_error"], 0)
        for name in set(masks.EFFECTS) - {"split_horz_out"}:
            with self.subTest(name=name), self.assertRaisesRegex(AssertionError, "wrong geometry"):
                masks.evaluate(record, name)

    def test_dissolve_and_random_choices(self):
        from random import Random
        palette = dict(r="2211ee", b="ee3311", w="ffffff")
        def recording(seed):
            record = stripes()
            record.update(version="test",sha256="deck",session_sha256=str(seed),windowed=True,
                          gl_disabled=False,imported=dict(kind=42,subtype=0,duration_ms=1600))
            ranks = list(range(2160))
            if seed == -1:
                # Periodic interleaved stripes cover every region at once.
                ranks = [(i%60*17%60)*36+i//60 for i in range(2160)]
            elif seed:
                Random(seed).shuffle(ranks)
            frames = record["frames"] = []
            for tick in range(51):
                order = iter(ranks)
                row = "".join(c if c=="w" else "b" if next(order)<tick*67.5 else "r"
                              for c in record["initial"])
                frames.append(dict(seconds=.025+.05*tick,row=row,bgr="".join(palette[c] for c in row)))
            return record
        a,b = recording(1),recording(2)
        corrupt = deepcopy(a)
        masks.corrupt(corrupt,"reversed_pixel")
        with self.assertRaisesRegex(AssertionError,"random reveal reversed"):
            masks.evaluate(corrupt,"random")
        for item in (a,b):
            self.assertEqual(masks.evaluate(item,"random")["result"],"passed")
        self.assertEqual(masks.compare_choices(a,b)["result"],"distinct_patterns")
        with self.assertRaisesRegex(AssertionError,"reused"):
            masks.compare_choices(a,a)
        for field in ("reader","version","sha256","imported","windowed","gl_disabled"):
            with self.subTest(field=field),self.assertRaisesRegex(AssertionError,"conditions"):
                masks.compare_choices(a,dict(b,**{field:None}))
        repeated = dict(a,session_sha256="another",frames=a["frames"][::3]+a["frames"][-1:])
        self.assertEqual(masks.compare_choices(a,repeated)["result"],"inconclusive")
        wipe = recording(0)
        bars = recording(-1)
        for item in (a,wipe,bars):
            item["imported"]["kind"] = 40
        self.assertEqual(masks.evaluate(a,"dissolve")["result"],"passed")
        for item in (wipe,bars):
            with self.assertRaisesRegex(AssertionError,"dispersed"):
                masks.evaluate(item,"dissolve")
        masks.corrupt(a,"frozen_middle")
        with self.assertRaises(AssertionError):
            masks.evaluate(a,"dissolve")

    def test_horizontal_marker_required_on_both_pages(self):
        from tempfile import TemporaryDirectory
        from zipfile import ZipFile

        with TemporaryDirectory() as tmp, ZipFile(folder/"push_u.pptx") as source:
            target = Path(tmp)/"push_u.pptx"
            for page in (1,2):
                with ZipFile(target,"w") as dest:
                    for part in source.namelist():
                        data = source.read(part)
                        if part == f"ppt/slides/slide{page}.xml":
                            assert data.count(b'y="4686300"')==1
                            data = data.replace(b'y="4686300"',b'y="4686299"')
                        dest.writestr(part,data)
                with self.assertRaises(AssertionError):
                    masks.check_package(folder/"push.pptx",target)

    def test_native_page_join_between_grid_lines(self):
        for name,side,vertical in (("push_r","left",False),("push_d","top",True)):
            positions = masks.scan_positions([1280,720],vertical)
            for edge in (positions[0],positions[8],positions[8]+3,positions[-1]):
                def read(x,y):
                    delta = (y if vertical else x)-edge
                    return 0 if delta==0 else 0xee3311 if delta<0 else 0x2211ee
                frame = dict(seconds=.5)
                frame["row"] = masks.sample(read,640,360,1280,name,frame)
                native = masks.native_seams([frame],side)
                self.assertEqual(native,[dict(seconds=.5,position=edge,neighbours="br",on_grid=edge in positions)])
                for control in ("wide_seam","missing_native","interior_black","wrong_native"):
                    broken = dict(frames=[frame.copy()],native_seams=native,incoming_side=side)
                    masks.corrupt(broken,control)
                    with self.subTest(name=name,control=control),self.assertRaises(AssertionError):
                        masks.native_seams(broken["frames"],side)

    def test_vertical_motion_and_wipe(self):
        # Build cropped pages at whole-row offsets, independent of the
        # sub-cell rasterizer used to fit recorded frames.
        red = "r"*16+"w"*4+"r"*16
        blue = red.replace("r","b")
        palette = dict(r="2211ee",b="ee3311",w="ffffff")
        def capture(effect, direction):
            frames = []
            for tick in range(58):
                n = min(tick,36)
                incoming = blue[36-n:] if effect in ("push","cover") else blue[:n]
                outgoing = red[:36-n] if effect in ("push","pull") else red[n:]
                rows = incoming+outgoing
                if direction=="u":
                    rows = rows[::-1]
                frames.append(dict(seconds=.03+tick*1.6/36,row="".join(c*64 for c in rows),
                                   bgr="".join(palette[c]*64 for c in rows)))
            return dict(reader="Microsoft PowerPoint",initial=frames[0]["row"],frames=frames,final_slide=2)

        for name in masks.VERTICAL:
            kind,direction = name.split("_")
            record = capture(kind,direction)
            expected = kind+("_bottom" if direction=="u" else "_top")
            with self.subTest(name=name):
                self.assertEqual(masks.evaluate(record,name)["choice"],expected)
                self.assertEqual(masks.pixel_result(record,None)["choice"],expected)
                with self.assertRaisesRegex(AssertionError,"wrong direction"):
                    masks.evaluate(record,kind+("_d" if direction=="u" else "_u"))
                wrong = "push" if kind=="wipe" else "wipe"
                with self.assertRaisesRegex(AssertionError,"page geometry"):
                    masks.evaluate(record,wrong+"_"+direction)
                if kind!="wipe":
                    masks.corrupt(record,"broken_moving_marker")
                    with self.assertRaisesRegex(AssertionError,"page geometry"):
                        masks.evaluate(record,name)

    def test_horizontal_slide_choices(self):
        def capture(kind,side):
            record = stripes()
            record.update(reader="Microsoft PowerPoint",frames=[])
            red = record["initial"][:64]
            blue = red.replace("r","b")
            palette = dict(r="2211ee",b="ee3311",w="ffffff")
            for tick in range(51):
                n = min(tick*2,64)
                # Compose cropped strips of the two original pages.
                incoming = blue[:n] if kind=="pull" else blue[64-n:]
                outgoing = red[n:] if kind=="cover" else red[:64-n]
                line = incoming+outgoing
                if side=="right":
                    line = line[::-1]
                raw = "".join(palette[c] for c in line)
                record["frames"].append(dict(seconds=.025+tick*.05,row=line*36,bgr=raw*36))
            return record

        def session(kind,side,session_id):
            return dict(capture(kind,side),version="test",sha256="random-deck",windowed=True,
                        gl_disabled=False,imported=None,session_sha256=session_id)

        first = session("push","left","a")
        for kind,side,status in (("push","right","distinct_patterns"),
                                 ("cover","left","distinct_patterns"),
                                 ("push","left","inconclusive")):
            other = session(kind,side,"b")
            other["choice"] = "fade"  # Ignore untrusted cached labels.
            self.assertEqual(masks.compare_choices(first,other)["result"],status)

        for kind in ("push","cover","pull"):
            for side in ("left","right"):
                record = capture(kind,side)
                choice = kind+"_"+side
                self.assertEqual(masks.evaluate(record,"random")["choice"],choice)
                name = kind+("_r" if side=="left" else "_l")
                if name in masks.SLIDES:
                    self.assertEqual(masks.evaluate(record,name)["choice"],choice)
                wrong = kind+("_l" if side=="left" else "_r")
                if wrong in masks.SLIDES:
                    with self.assertRaisesRegex(AssertionError,"wrong direction"):
                        masks.evaluate(record,wrong)
                with self.assertRaisesRegex(AssertionError,"page geometry"):
                    masks.evaluate(record,"cover_l" if kind!="cover" else "pull_l")
                masks.corrupt(record,"broken_moving_marker")
                with self.assertRaisesRegex(AssertionError,"page geometry"):
                    masks.evaluate(record,"random")

    def test_incoming_spin_direction(self):
        from math import cos, sin, tau
        record = stripes()
        record["reader"] = "Microsoft PowerPoint"
        palette = dict(r="2211ee", b="ee3311", w="ffffff")
        for direction in (-1,1,0):
            frames = record["frames"] = []
            for i in range(51):
                t = min(1,i/32)
                angle = direction*(t-1)*tau
                a,b = cos(angle),sin(angle)
                grid = []
                for j,c in enumerate(record["initial"]):
                    x,y = j%64-31.5,j//64-17.5
                    u,v = abs(x*a+y*b),abs(y*a-x*b)
                    grid.append(c if u>32*t or v>18*t else "w" if u<2*t else "b")
                frames.append(dict(seconds=.025+i*.05,row="".join(grid),viewport=[1280,720],
                                   bgr="".join(palette[c] for c in grid)))
            if direction == -1:
                self.assertEqual(masks.evaluate(record,"newsflash")["result"],"passed")
                for tick in (2,18):
                    original = frames[tick]
                    frames[tick] = dict(original, row="b"*64+original["row"][64:],
                                        bgr="ee3311"*64+original["bgr"][384:])
                    with self.assertRaises(AssertionError):
                        masks.evaluate(record,"newsflash")
                    frames[tick] = original
            else:
                with self.assertRaises(AssertionError):
                    masks.evaluate(record,"newsflash")

    def test_box_zoom_direction_and_cut(self):
        record = stripes()
        record["reader"] = "Microsoft PowerPoint"
        for name, reverse in (("zoom_out","zoom_in"),("zoom_in","zoom_out")):
            frames = record["frames"] = []
            for i in range(51):
                edge = min(32,i)
                outside = name == "zoom_in"
                if outside:
                    edge = 32-edge
                row = "".join("w" if 30<=x<34 else
                              "b" if ((abs(x-31.5)<edge and abs(y-17.5)<edge*9/16) != outside) else "r"
                              for y in range(36) for x in range(64))
                raw = "".join(dict(r="2211ee",b="ee3311",w="ffffff")[c] for c in row)
                frames.append(dict(seconds=.025+i*.05,row=row,bgr=raw,viewport=[1280,720]))
            self.assertEqual(masks.evaluate(record,name)["result"],"passed")
            with self.assertRaises(AssertionError):
                masks.evaluate(record,reverse)
            for f in frames[1:]:
                f.update(row=frames[-1]["row"],bgr=frames[-1]["bgr"])
            with self.assertRaises(AssertionError):
                masks.evaluate(record,name)
            record.update(reader="LibreOffice Impress",imported=dict(kind=43,subtype=0,duration_ms=1600))
            self.assertEqual(masks.evaluate(record,name)["result"],"cut_instead_of_zoom")
            record["reader"] = "Microsoft PowerPoint"

    def test_flip_direction_and_intermediate_faces(self):
        from math import cos, pi, sin
        palette = dict(r="2211ee", b="ee3311", k="000000", w="ffffff")
        for direction in ("l", "r"):
            record = stripes()
            record["reader"] = "Microsoft PowerPoint"
            frames = record["frames"] = []
            for tick in range(41):
                angle = pi*tick/40
                incoming = tick > 20
                half = round(32*abs(cos(angle)))
                sign = 1 if (direction == "r") == incoming else -1
                cells = []
                for y in range(-18,18):
                    for x in range(-32,32):
                        if abs(x+.5) >= half or abs(y+.5) >= 18-(4-sign*3*(x+.5)/half)*sin(angle):
                            cells.append("k")
                        elif abs(x+.5) < half*.05:
                            cells.append("w")
                        else:
                            cells.append("b" if incoming else "r")
                frames.append(dict(seconds=.05+.04*tick, row="".join(cells),
                                   bgr="".join(palette[c] for c in cells)))
            frames.extend(dict(frames[-1], seconds=t) for t in (1.9,2.2,2.5))
            name = "flip_"+direction
            self.assertEqual(masks.evaluate(record,name)["result"],"passed")
            with self.assertRaisesRegex(AssertionError,"direction"):
                masks.evaluate(record,"flip_r" if direction=="l" else "flip_l")
            skipped = deepcopy(record)
            del skipped["frames"][17:24]
            with self.assertRaises(AssertionError):
                masks.evaluate(skipped,name)
            with self.assertRaises(AssertionError):
                masks.evaluate(record,"fade")

    def test_fade_and_cut_are_not_flips(self):
        record = stripes()
        record["imported"] = dict(kind=37, subtype=101, duration_ms=1600)
        frames = record["frames"] = []
        for tick in range(51):
            p = min(1,tick/32)
            rgb = bytes(round(a+(b-a)*p) for a,b in zip((34,17,238),(238,51,17)))
            tone = masks.color(int.from_bytes(rgb,"big"))
            frames.append(dict(seconds=.05+.05*tick, row=(tone*30+"wwww"+tone*30)*36,
                               bgr=(rgb.hex()*30+"ffffff"*4+rgb.hex()*30)*36))
        self.assertEqual(masks.evaluate(record,"fade")["result"],"passed")
        random = dict(record, imported=dict(kind=42,subtype=0,duration_ms=1600))
        self.assertEqual(masks.evaluate(random,"random")["choice"],"fade")
        with self.assertRaises(AssertionError):
            masks.evaluate(random,"fade")
        broken = deepcopy(random)
        broken["frames"][16].update(row=frames[12]["row"],bgr=frames[12]["bgr"])
        with self.assertRaisesRegex(AssertionError,"fade reversed"):
            masks.evaluate(broken,"random")
        flash = deepcopy(record)
        flash["frames"][1].update(row="w"*2304, bgr="ffffff"*2304)
        flash.update(masks.evaluate(flash,"fade"))
        self.assertEqual(flash["result"],"white_before_fade")
        masks.corrupt(flash,"repeated_flash")
        with self.assertRaises(AssertionError):
            masks.evaluate(flash,"fade")
        self.assertEqual(masks.evaluate(record,"flip_l")["result"],"fade_instead_of_flip")
        record["reader"] = "Microsoft PowerPoint"
        with self.assertRaises(AssertionError):
            masks.evaluate(record,"flip_l")
        record["reader"] = "LibreOffice Impress"
        for frame in frames[1:]:
            frame.update(row=frames[-1]["row"], bgr=frames[-1]["bgr"])
        with self.assertRaises(AssertionError):
            masks.evaluate(record,"flip_l")
        record["imported"].update(kind=0,subtype=0)
        self.assertEqual(masks.evaluate(record,"flip_l")["result"],"cut_instead_of_flip")
        with self.assertRaises(AssertionError):
            masks.evaluate(record,"fade")
        for control in ("changed_import","changed_duration","late_cut","returned_to_red",
                        "unreadable_color","stale_grid"):
            broken = deepcopy(record)
            masks.corrupt(broken,control)
            with self.subTest(control=control), self.assertRaises(AssertionError):
                masks.evaluate(broken,"flip_l")

    def test_strips_and_corner_slide(self):
        for corner in ("rd", "ld", "ru", "lu"):
            def orient(rows):
                if corner[0] == "l":
                    rows = [line[::-1] for line in rows]
                return "".join(rows if corner[1] == "d" else rows[::-1])

            name = "strips_"+corner
            for slide in (False, True):
                record = stripes()
                frames = record["frames"] = []
                base = record["initial"][:64]
                for tick in range(49):
                    t = tick/48
                    if slide:
                        w, h = round(t*64), round(t*36)
                        edge = "".join("w" if abs(i+.5-64*t+32) < 1.6 else "b" for i in range(w))
                        rows = [edge+base[w:]]*h+[base]*(36-h)
                    else:
                        rows = []
                        for band in range(12):
                            n = max(0, min(64, round((23*t-band)*64/12)))
                            rows.extend([base[:n].replace("r","b")+base[n:]]*3)
                    frames.append(dict(seconds=.05+1.6*t, row=orient(rows), viewport=[1280,720]))
                frames.append(dict(frames[-1], seconds=2.5))
                result = masks.evaluate(record, name)
                self.assertEqual(result["result"], "corner_slide_instead_of_strips" if slide else "passed")
                for other in ("rd", "ld", "ru", "lu"):
                    if other != corner:
                        with self.assertRaises(AssertionError):
                            masks.evaluate(record, "strips_"+other)
                for control in ("swapped_cells", "lost_bar", "lost_color", "reverted"):
                    broken = deepcopy(record)
                    masks.corrupt(broken, control)
                    with self.assertRaises(AssertionError):
                        masks.evaluate(broken,name)
                if slide and corner == "ld":
                    # At 49 columns, 27 rows and one black boundary row, ideal
                    # cell centres put the bar 0.011 grid steps past the edge.
                    # Recreate the pattern on a non-integral pixel grid.
                    probe = deepcopy(record)
                    for frame in probe["frames"]:
                        frame["viewport"] = [3440, 1369]
                    edge = "b"*15+"wwww"+"b"*30+base[49:]
                    seam = "k"*49+base[49:]
                    sample = probe["frames"][37]
                    sample["row"] = orient([edge]*27+[seam]+[base]*8)
                    detail = masks.evaluate(probe, name)
                    self.assertEqual(detail["seams"], [[sample["seconds"], "row", 49]])
                    self.assertLessEqual(detail["max_gap_px"], 1)
                    sample["row"] = orient([edge]*28+[seam]+[base]*7)
                    with self.assertRaisesRegex(AssertionError, "wrong geometry"):
                        masks.evaluate(probe, name)
                    for invalid in (None, [3440,1368], [0,0]):
                        sample["viewport"] = invalid
                        with self.assertRaisesRegex(AssertionError, "viewport"):
                            masks.evaluate(probe, name)
                if slide:
                    record["reader"] = "PowerPoint"
                    with self.assertRaises(AssertionError):
                        masks.evaluate(record,name)
                    record["reader"] = "LibreOffice Impress"
                    frames[32]["row"] = frames[32]["row"].replace("b","k",1)
                    with self.assertRaises(AssertionError):
                        masks.evaluate(record,name)

    def test_comb_and_random_axes(self):
        for effect in ("comb", "randomBar"):
            for axis, other in (("horz","vert"), ("vert","horz")):
                name = effect+"_"+axis
                record = scanlines(axis=="horz", effect=="comb")
                with self.subTest(name=name):
                    result = masks.evaluate(record, name)
                    self.assertEqual(result["result"], "passed")
                    if effect == "comb":
                        self.assertEqual(result["teeth"], 4)
                    with self.assertRaises(AssertionError):
                        masks.evaluate(record, effect+"_"+other)
                for control in ("swapped_cells", "lost_bar", "lost_color", "reverted"):
                    broken = deepcopy(record)
                    masks.corrupt(broken, control)
                    with self.subTest(name=name, control=control), self.assertRaises(AssertionError):
                        masks.evaluate(broken, name)

    def test_reader_differences_require_evidence(self):
        comb = scanlines(True, True)
        frame = comb["frames"][20]
        frame["row"] = frame["row"][:20]+"k"+frame["row"][21:]
        bars = scanlines(False)
        frame2 = bars["frames"][32]
        col = frame2["row"].index("b")
        row = list(frame2["row"])
        row[col::64] = "r"*36
        frame2["row"] = "".join(row)
        for record, name, status in [(comb,"comb_horz","black_comb_seam"),
                                    (bars,"randomBar_vert","reappearing_bars")]:
            self.assertEqual(masks.evaluate(record,name)["result"],status)
            record["reader"] = "Microsoft PowerPoint"
            with self.assertRaises(AssertionError):
                masks.evaluate(record,name)
        comb["reader"] = "LibreOffice Impress"
        frame["row"] = frame["row"].replace("r","k",1)
        with self.assertRaises(AssertionError):
            masks.evaluate(comb,"comb_horz")

    def test_clockwise_spokes_and_wedge(self):
        from math import atan2, pi
        for spokes in (0, 1, 2, 3, 4, 8):
            name = f"wheel_{spokes}" if spokes else "wedge"
            record = stripes()
            frames = record["frames"] = []
            phases = []
            for y in range(36):
                for x in range(64):
                    angle = atan2(y-17.5, (x-31.5)*(1 if spokes else 9/16)) + pi/2
                    degrees = angle*180/pi % 360
                    phases.append(degrees*spokes % 360 if spokes else 2*min(degrees,360-degrees))
            for step in range(37):
                grid = "".join("w" if c=="w" else "b" if phase <= 10*step else "r"
                               for c,phase in zip(record["initial"],phases))
                frames.append(dict(seconds=.05+step*1.6/36, row=grid))
            frames.append(dict(seconds=2.5, row=grid))
            with self.subTest(name=name):
                self.assertEqual(masks.evaluate(record,name)["result"], "passed")
                with self.assertRaises(AssertionError):
                    masks.evaluate(record, "wheel_1" if spokes != 1 else "wheel_2")
                if spokes == 8:
                    broken = deepcopy(record)
                    for step, frame in enumerate(broken["frames"]):
                        color = "r" if step < 18 else "b"
                        frame["row"] = frame["row"][:49]+color+frame["row"][50:]
                    with self.assertRaisesRegex(AssertionError,"late spoke boundary"):
                        masks.evaluate(broken,name)
                if spokes == 4:
                    broken = deepcopy(record)
                    half = ("b"*30+"w"*4+"r"*30)*36
                    broken["frames"].insert(-1, dict(seconds=1.68, row=half))
                    self.assertEqual(masks.evaluate(broken,name)["result"], "last_frame_reverted")
                    broken["reader"] = "Microsoft PowerPoint"
                    with self.assertRaisesRegex(AssertionError,"blue cell reverted"):
                        masks.evaluate(broken,name)
                    broken["reader"] = "LibreOffice Impress"
                    broken["frames"][-2]["row"] = half[::-1]
                    with self.assertRaisesRegex(AssertionError,"blue cell reverted"):
                        masks.evaluate(broken,name)
                if spokes == 3:
                    flash = deepcopy(record)
                    first = flash["frames"][0]
                    pos = 19*64+29
                    first["row"] = first["row"][:pos]+"b"+first["row"][pos+1:]
                    result = masks.evaluate(flash,name)
                    self.assertEqual(result["result"], "spoke_edge_flash")
                    self.assertEqual(result["flashes"][0]["x"], 29)
                    flash["reader"] = "Microsoft PowerPoint"
                    with self.assertRaisesRegex(AssertionError,"blue cell reverted"):
                        masks.evaluate(flash,name)
                if spokes:
                    for f in frames:
                        f["row"] = "".join(f["row"][i:i+64][::-1] for i in range(0,len(grid),64))
                    with self.assertRaises(AssertionError):
                        masks.evaluate(record,name)

    def test_speed_is_independent_of_geometry(self):
        record = stripes()
        for f in record["frames"][:-1]:
            f["seconds"] /= 2
        with self.assertRaises(AssertionError):
            masks.evaluate(record, "split_horz_out")

    def test_distinct_causes(self):
        original = stripes()
        for control, reason in [("lost_bar", "stationary bar"), ("lost_color", "missing slide color"),
                                ("reverted", "blue cell reverted"), ("swapped_cells", "wrong geometry")]:
            record = deepcopy(original)
            masks.corrupt(record, control)
            with self.subTest(control=control), self.assertRaisesRegex(AssertionError, reason):
                masks.evaluate(record, "split_horz_out")


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Assertions required")
    folder = Path(sys.argv.pop(1))
    for name in masks.EFFECTS:
        masks.check_package(folder/"push.pptx", folder/(name+".pptx"))
    unittest.main()
