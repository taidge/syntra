"""Recompute slide audio activity from process-specific samples, offline."""
import argparse
from copy import deepcopy
from itertools import groupby
import json
import sys
from pathlib import Path

import transition_playback as meter

EXPECTED = ["repeating", "repeating", "quiet", "once"]
SOURCE = "transition-sounds.pptx"
INPUTS = {"source": SOURCE, "edited":"transition-sounds-edited.pptx"}


def verify(folder, report, powerpoint):
    assert report["version"] and report["result"] in ("passed", "differences")
    assert report["meter_sha256" if powerpoint else "script_sha256"] == meter.digest(Path(meter.__file__))
    files = dict(INPUTS)
    if not powerpoint:
        assert report["manual_advance"] is True and report["visual_effects"] is True
        for key, script in (("runner", "check-writer-revisions-lo.py"), ("playback", "impress_playback.py")):
            assert report[key+"_sha256"] == meter.digest(Path(__file__).with_name(script))
        assert len({row["process"] for row in report["runs"].values()}) == 1
        assert all(row["stage"] == "closed" for row in report["runs"].values())
        files.update(force_loop=SOURCE, force_loop_stop=SOURCE)
    assert report["runs"].keys() == files.keys()
    activities = {}
    for key,name in files.items():
        row = report["runs"][key]
        assert row["source"] == name and row["sha256"] == meter.digest(folder/name)
        assert row["process"] > 0
        assert "failure" not in row and len(row["pages"]) == 4
        activities[key] = meter.analyze(row["pages"])
        assert activities[key] == row["activity"]
        for page, (frames, activity) in enumerate(zip(row["pages"], activities[key], strict=True), 1):
            bursts = sum(active for active, _ in groupby(frames, lambda frame: frame[1] > .002))
            if activity == "repeating":
                assert bursts >= 3, ("expected separate pulses", key, page, bursts)
            elif page in (1, 4) and activity == "once":
                assert bursts == 1, ("expected one pulse", key, page, bursts)
    if not powerpoint:
        assert activities["force_loop"] == ["repeating","repeating","repeating","once"]
        assert activities["force_loop_stop"] == EXPECTED
    ok = all(activities[key] == EXPECTED for key in INPUTS)
    assert report["result"] == ("passed" if ok else "differences")
    return activities


def compare_import(folder, report):
    import impress_pages
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"crates/export/tests"))
    observed, readers = impress_pages.read_observations(folder)
    assert observed["version"] == report["version"], "different Impress versions"
    results = impress_pages.verify_sounds(folder, observed["sounds"], readers)
    for key, name in INPUTS.items():
        row = results[Path(name).stem]
        assert row["sha256"] == report["runs"][key]["sha256"], "different playback input"
        print(key, "import and save differences", row["differences"])
    return any(row["differences"] for row in results.values())


def check(folder, powerpoint, pages=None):
    path = folder/("powerpoint/sounds.json" if powerpoint else "impress-sounds.json")
    report = json.loads(path.read_text(encoding="utf8"))
    activity = verify(folder, report, powerpoint)
    controls = ["silence", "removed-page", "sampling-gap", "swapped-deck", "wrong-result",
                "steady-signal", "double-pulse", "missing-pre-roll", "early-pulse"]
    if not powerpoint:
        controls.extend(["restarted", "failed-close"])
    for control in controls:
        changed = deepcopy(report)
        source = changed["runs"]["source"]
        if control == "silence":
            for frame in source["pages"][3]:
                frame[1] = 0
        elif control == "double-pulse":
            # Two short bursts can still fit inside the single-pulse time gate.
            for index, frame in enumerate(source["pages"][3]):
                frame[1:] = [.1 if index in (1, 3) else 0, 1]
        elif control == "restarted":
            source["process"] += 1
        elif control == "failed-close":
            source["stage"] = "close"
        elif control == "early-pulse":
            source["pages"][0][0][1:] = [.1, 1]
        elif control == "missing-pre-roll":
            source["pages"][0] = [row for row in source["pages"][0] if row[0] >= 0]
        elif control == "steady-signal":
            source["activity"][0] = "repeating"
            for frame in source["pages"][0]:
                if frame[0] >= 0:
                    frame[1:] = [.1, 1]
        elif control == "removed-page":
            del source["pages"][1]
        elif control == "sampling-gap":
            frames = source["pages"][2]
            frames[:] = [row for row in frames if not .3 < row[0] < 1.2]
        elif control == "swapped-deck":
            source["sha256"] = changed["runs"]["edited"]["sha256"]
        else:
            changed["result"] = "passed" if report["result"] == "differences" else "differences"
        try:
            verify(folder, changed, powerpoint)
        except AssertionError:
            continue
        raise AssertionError("Accepted corrupt playback: " + control)
    print(report["result"], activity)
    if pages and compare_import(pages, report):
        return "differences"
    return report["result"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    reader = parser.add_mutually_exclusive_group()
    reader.add_argument("--powerpoint", action="store_true")
    reader.add_argument("--pages", type=Path, help="link Impress playback to the matching --phase impress directory")
    parser.add_argument("--strict", action="store_true")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions required")
    if check(args.folder, args.powerpoint, args.pages) != "passed" and args.strict:
        raise SystemExit("Transition playback differences")
