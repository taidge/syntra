"""Compare identical exported transitions with and without Impress OpenGL."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

from impress_playback import cases as prepare_cases, check_transition_controls, verify_group

NAMES = ("blinds_horz", "diamond", "checker_horz", "plus", "wheel_4",
         "wheel_3", "comb_horz", "comb_vert", "randomBar_vert", "circle")


def collect(folder, soffice):
    target = folder / "no-gl"
    target.mkdir()
    for name in ("push", *NAMES):
        shutil.copyfile(folder/(name+".pptx"), target/(name+".pptx"))
    runner = Path(__file__).with_name("check-writer-revisions-lo.py")
    # On Windows the bundled sys.executable can point to python-core's
    # directory. The sibling launcher also configures the UNO runtime.
    launcher = Path(soffice).resolve(strict=True).with_name("python.exe")
    subprocess.run([launcher, "-B", runner, soffice, target/(NAMES[0]+".pptx"),
                    "playback", "--also", *NAMES[1:]],
                   env={**os.environ, "SAL_DISABLEGL":"1"}, check=True)


def grid_errors(frames):
    """Replay the same bitmap at vertical offsets within half a grid cell."""
    ys = frames[0]["ys"]
    scans = [f["scan"] for f in frames]
    radius = min(ys[0], len(scans[0])-1-ys[-1], len(scans[0])//72-1)
    def error(scan, offset):
        # With six equal slats, reveal the first k rows in every slat.
        rows = [scan[y+offset] for y in ys]
        return min(sum((i%6 < k) != (c == "b") for i,c in enumerate(rows))
                   for k in range(7))/len(rows)
    return {str(d):max(error(s,d) for s in scans) for d in range(-radius,radius+1)}


def compare(folder):
    report = {"result":"incomplete", "runs":{}}
    path = folder/"transition-renderers.json"
    path.write_text(json.dumps(report), encoding="utf8")
    with TemporaryDirectory() as tmp:
        for disabled, directory in [(False,folder), (True,folder/"no-gl")]:
            cases = {}
            for name in NAMES:
                package = directory/(name+".pptx")
                assert package.read_bytes() == (folder/package.name).read_bytes()
                list(prepare_cases(package, Path(tmp)))
                record = verify_group(package, Path(tmp), directory, "LibreOffice Impress")[name]
                assert record["gl_disabled"] is disabled
                assert record["version"] == report.setdefault("version",record["version"])
                data = (directory/(name+"-evidence.json")).read_bytes()
                cases[name] = {k:v for k,v in record.items() if k not in ("frames","initial")}
                cases[name].update(controls=check_transition_controls(record,name),
                                   frames=len(record["frames"]), evidence_sha256=sha256(data).hexdigest())
                if name == "blinds_horz":
                    errors = grid_errors(record["frames"])
                    assert errors["0"] == record["max_error"]
                    cases[name]["grid_error_by_offset_px"] = errors
                print(name, "SAL_DISABLEGL=1" if disabled else "default", record["result"],
                      round(record["delay"],3), round(record["duration"],3))
            report["runs"]["disabled" if disabled else "default"] = cases
    report["changed"] = [name for name in NAMES if report["runs"]["disabled"][name]["result"]
                         != report["runs"]["default"][name]["result"]]
    ok = all(row["result"] == "passed" for run in report["runs"].values() for row in run.values())
    report["result"] = "passed" if ok else "playback_difference"
    path.write_text(json.dumps(report, indent=2), encoding="utf8")
    return 0 if ok else 2


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder",type=Path)
    parser.add_argument("--soffice", help="Collect the second run with LibreOffice Python before comparing")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions required")
    directory = args.folder.resolve(strict=True)
    if args.soffice:
        collect(directory, args.soffice)
    sys.exit(compare(directory))
