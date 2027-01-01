"""Windowed slideshow telemetry. Capture only the isolated process's numeric peaks."""
from hashlib import sha256
import json
from pathlib import Path
import shutil
import sys
import time


def digest(file):
    return sha256(file.read_bytes()).hexdigest()


def capture(pid, enter, current, page):
    # Slide advance can block the API thread for an entire fade. Sample on a
    # separate COM apartment so an early pulse is still visible.
    from concurrent.futures import ThreadPoolExecutor
    from threading import Event
    import comtypes
    from pycaw.pycaw import AudioUtilities, IAudioMeterInformation

    # A reused process must be silent for two full 200 ms test pulses
    # before the first slide. Keep the pre-roll for independent replay.
    lead = .4 if page == 0 else 0
    ready = Event()
    def meter():
        comtypes.CoInitialize()
        try:
            frames = []
            refresh_at = 0.
            while True:
                if time.perf_counter() >= refresh_at:
                    meters = [s._ctl.QueryInterface(IAudioMeterInformation)
                              for s in AudioUtilities.GetAllSessions() if s.ProcessId == pid]
                    refresh_at = time.perf_counter() + .10
                peak = max((m.GetPeakValue() for m in meters), default=0.)
                frames.append([time.perf_counter(), round(peak, 6), len(meters)])
                # Session discovery can block. Start the clock only when the
                # first real reading exists, independently of page loading.
                elapsed = frames[-1][0] - frames[0][0]
                if elapsed >= lead:
                    ready.set()
                if elapsed >= lead + 1.85:
                    return frames
                time.sleep(.012)
        finally:
            comtypes.CoUninitialize()

    with ThreadPoolExecutor(max_workers=1) as worker:
        result = worker.submit(meter)
        if not ready.wait(2):
            result.result()
            raise TimeoutError("Audio meter startup")
        start = time.perf_counter()
        enter(page)
        frames = [[round(stamp-start,4), peak, count] for stamp,peak,count in result.result() if lead or stamp >= start]
    assert current() == page, ("unexpected slide", page)
    return frames


def analyze(pages):
    results = []
    for page, frames in enumerate(pages, 1):
        count = sum(t >= 0 for t, _, _ in frames)
        assert count >= 20, ("too few samples after advance", page, count)
        assert frames[-1][0] >= 1.5, ("short capture", page, frames[-1][0])
        if page == 1:
            assert frames[0][0] <= -.35, "missing pre-roll"
            assert all(peak <= .002 for t,peak,_ in frames if t < 0), "audio before show"
        else:
            assert frames[0][0] >= 0
        assert next(t for t,_,_ in frames if t >= 0) < .16
        for a, b in zip(frames, frames[1:]):
            assert 0 < b[0]-a[0] < .25, ("sampling gap", page, a[0], b[0])
        assert all(0 <= peak <= 1 and streams >= 0 and (streams or peak == 0) for _,peak,streams in frames)
        active = [t for t,peak,_ in frames if peak > .002 and (page in (1,4) or t > .18)]
        late = [t for t in active if t > .75]
        results.append("repeating" if late and max(active)-min(active) >= .65
                       else "once" if active and max(active)-min(active) < .25 and min(active)<1. else "quiet" if not active else "uncertain")
    assert len(results) == 4 and results[0] in ("once","repeating") and results[3] == "once", results
    return results


def impress(folder, run_isolated):
    from impress_playback import stop_show
    import psutil
    import pycaw.pycaw  # initialize before opening the first slide
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"crates/export/tests"))
    import transition_sounds as suite

    report = dict(result="incomplete", manual_advance=True, visual_effects=True,
                  script_sha256=digest(Path(__file__)), runs={},
                  runner_sha256=digest(Path(__file__).with_name("check-writer-revisions-lo.py")),
                  playback_sha256=digest(Path(__file__).with_name("impress_playback.py")))
    output = folder/"impress-sounds.json"

    def save():
        output.write_text(json.dumps(report, indent=2), encoding="utf8")

    def series(directory, load, option, toolkit, version):
        report["version"] = version
        pid, = [p.pid for p in psutil.process_iter(["name", "cmdline"])
                if p.info["name"] == "soffice.bin" and (directory/"profile").as_uri() in str(p.info["cmdline"])]
        for name, source in (("source", suite.SOURCE), ("edited", suite.EDITED),
                             ("force_loop", suite.SOURCE), ("force_loop_stop", suite.SOURCE)):
            play(directory, load, option, toolkit, pid, name, source)

    def play(directory, load, option, toolkit, pid, name, source):
        path = folder/source
        suite.check(suite.unpack(path), source == suite.EDITED)
        copy = directory/(name+".pptx")
        shutil.copyfile(path,copy)
        row = report["runs"][name] = dict(source=source, process=pid, sha256=digest(copy), pages=[])

        def stage(label):
            row["stage"] = label
            save()

        try:
            # The normal editor can schedule a ListBox resize during close.
            # Preview still supports the live controller and both sound controls.
            stage("open")
            doc = load(copy, read_only=True, extra=(option("Preview", True),))
            doc.CurrentController.Frame.LayoutManager.setVisible(False)
            show = doc.Presentation
            stage("prepare")
            # Advance manually on every run. Otherwise a timer from the first
            # slide can fire while a later slide is being sampled.
            for i in range(4):
                page = doc.DrawPages.getByIndex(i)
                page.Change = 0
                assert page.Change == 0
            if name.startswith("force"):
                doc.DrawPages.getByIndex(0).LoopSound = True
                assert doc.DrawPages.getByIndex(0).LoopSound
                doc.DrawPages.getByIndex(2).Sound = name == "force_loop_stop"
                assert bool(doc.DrawPages.getByIndex(2).Sound) == (name == "force_loop_stop")
            show.IsFullScreen = False
            show.IsAutomatic = False
            show.IsEndless = False
            def enter(page):
                if page:
                    show.Controller.gotoNextEffect()
                    return
                show.start()
                deadline = time.monotonic()+8
                while not show.isRunning() or not show.Controller:
                    if time.monotonic() > deadline:
                        raise TimeoutError("Missing Impress controller")
                    toolkit.processEventsToIdle()
                    time.sleep(.03)
            for i in range(4):
                stage("start" if i == 0 else "advance")
                row["pages"].append(capture(pid, enter, lambda:show.Controller.CurrentSlideIndex, i))
            stage("analyze")
            row["activity"] = analyze(row["pages"])
            stage("stop")
            stop_show(show, toolkit)
            stage("close")
            doc.close(True)
            toolkit.processEventsToIdle()
            stage("closed")
            print(name, row["activity"], flush=True)
        except Exception as exc:
            # The owner terminates the isolated process on failure. Further
            # bridge calls here can mask the original fault during shutdown.
            row["failure"] = dict(completed_pages=len(row["pages"]), error=str(exc))
            report["result"] = "failed"
            save()
            raise RuntimeError(f"Sound measurement failed for {name} at {row['stage']}: {exc}") from exc

    save()
    run_isolated(series)
    activity = {k:r["activity"] for k,r in report["runs"].items()}
    assert activity["force_loop"] == ["repeating","repeating","repeating","once"], activity
    expected = ["repeating","repeating","quiet","once"]
    assert activity["force_loop_stop"] == expected, activity
    report["result"] = "passed" if all(activity[k] == expected for k in ("source","edited")) else "differences"
    save()
