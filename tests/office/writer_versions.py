"""Compare paired Writer UNO observations, retaining failed exports."""
import argparse
import json
from pathlib import Path
import sys

from print_probes import compare_prints, digest, ROOT
from run_checks import require_writer_inputs, verify_lifecycle

SCRIPTS = ROOT/"e2e/tests"
sys.path.insert(0, str(ROOT/"crates/export/tests"))
from writer_pagination import PAGINATION_CASES, consumer_pagination


PARALLEL = {stem for stem in PAGINATION_CASES if stem.startswith("parallel")}


def read(folder):
    require_writer_inputs(folder)
    parts = {}
    failed = {}

    def part(name):
        log = folder/(name+".log")
        path = folder/("boundaries-"+name+".json")
        code = int((folder/(name+".exit")).read_text(encoding="utf-8-sig"))
        parts[name] = dict(log=digest(log), report=digest(path), exit=code)
        data = json.loads(path.read_bytes())
        if code:
            # An interrupted export is never evidence of a successful print.
            position = data["position"]
            assert name != "main" and data["result"] in ("failed", "running"), name
            assert position["file"] == name+".docx" and position["family"] == "pagination"
            assert position["sha256"] == digest(folder/position["file"])
            assert "error" in data or "timeout" in log.read_text(encoding="utf-8-sig").lower()
            failed[name] = position
            return None
        prefix = "LibreOffice lifecycle "
        events = [json.loads(line[len(prefix):]) for line in log.read_text(encoding="utf-8-sig").splitlines()
                  if line.startswith(prefix)]
        verify_lifecycle("boundaries", events)
        assert "result" not in data, name
        return data

    data = part("main")
    for role, script in (("observer", "writer_boundaries.py"), ("runner", "check-writer-revisions-lo.py"),
                         ("driver", "writer_downloads.py"), ("snapshot", "writer_review.py")):
        assert data[role+"_sha256"] == digest(SCRIPTS/script), (folder, script)
    assert data["pagination"].keys() == PAGINATION_CASES.keys() - PARALLEL
    for name in sorted(PARALLEL):
        one = part(name)
        if one is not None:
            assert one["pagination"].keys() == {name}, name
            for key in ("version", "os", "observer_sha256", "runner_sha256", "driver_sha256", "snapshot_sha256"):
                assert one[key] == data[key], (name, key)
            data["pagination"].update(one["pagination"])
    return data, parts, failed


def revisions(folder, data):
    results = {}
    for family in ("boundaries", "transitions", "edges"):
        cases = data["cases"][family]
        modes = {"source", "saved", "partial", "accepted", "rejected"}
        if family == "boundaries":
            modes.add("control")
        assert set(cases) == modes, family
        for mode, case in cases.items():
            name = "review-"+family if mode == "source" else family+"-"+mode
            assert digest(folder/(name+".docx")) == case["sha256"], name
            results[name] = case["sha256"], case["before"]
            actions = {"Accept", "Reject"} if mode in ("source", "control", "saved") else set()
            if mode == "source" and family != "edges":
                actions.add("Individual")
            assert set(case["outcomes"]) == actions, name
            for action, result in case["outcomes"].items():
                output = f"lo-{family}-{mode}-{action}"
                assert digest(folder/(output+".docx")) == result["sha256"], output
                results[output] = None, {k: v for k, v in result.items() if k != "sha256"}
    return results


def check_pagination(path, name, readings, errors):
    # The reader can produce a new discrepancy outside the known variants.
    # Preserve the failed assertion without hiding the rest of the batch.
    try:
        readings[name] = consumer_pagination(path, name, libreoffice=True)
    except AssertionError as error:
        frame = error.__traceback__
        while frame.tb_next:
            frame = frame.tb_next
        errors[name] = dict(check=frame.tb_frame.f_code.co_name, line=frame.tb_lineno,
                            message=str(error)[:256])


def compare_case(first, second, pdf, a, b):
    row = compare_prints(first/pdf, second/pdf)
    row["model"] = sorted(k for k in (a.keys() | b.keys()) - {"pdf_sha256"}
                          if k not in a or k not in b or a[k] != b[k])
    return row


def compare_downloads(first, second, program=None):
    """Reprint or replay a verified browser download group on a second build."""
    from writer_readback import readback

    packages = {p.stem:p.read_bytes() for p in first.glob("*.docx")}
    assert packages, first
    # Match the observer's actions independently. Neither a lost decision
    # nor a truncated pair of traces should count as agreement.
    actions = {name+"-"+action: name for name in packages
               for action in (("Accept", "Reject") if name.endswith(("pending", "partial")) else ("Open",))}

    def read_group(folder, install=None):
        if install:
            folder.mkdir()
        assert install or {p.stem for p in folder.glob("*.docx")} == packages.keys(), folder
        data = readback(folder, packages, "breaks", install and install/"python.exe",
                        install and install/"soffice.exe")
        assert data["observer_sha256"] == digest(SCRIPTS/"writer_breaks.py")
        assert data["cases"].keys() == actions.keys(), folder
        for key, name in actions.items():
            item = data["cases"][key]
            assert item["sha256"] == digest(folder/(name+".docx")), (folder, key)
            assert item["pdf_sha256"] == digest(folder/(key+".pdf")), (folder, key)
        return data

    a = read_group(first)
    b = read_group(second, program)
    assert a["version"] != b["version"], "expected different Writer builds"
    return dict(versions=[a["version"], b["version"]],
                reports=[digest(d/"writer-breaks.json") for d in (first, second)],
                files={k:compare_case(first, second, k+".pdf", a["cases"][k], b["cases"][k])
                       for k in sorted(actions)})


def compare(first, second):
    left, sources, failed = read(first)
    right, targets, blocked = read(second)
    assert left["version"] != right["version"] and left["os"] == right["os"]
    result = dict(versions=[left["version"], right["version"]], os=left["os"],
                  reports=[sources, targets], failed=[failed, blocked],
                  result="incomplete" if failed or blocked else "compared",
                  revisions={}, files={}, pagination=[{}, {}], unexpected=[{}, {}])
    a, b = revisions(first, left), revisions(second, right)
    assert a.keys() == b.keys()
    for name, (source, state) in a.items():
        assert b[name][0] == source, name
        other = b[name][1]
        result["revisions"][name] = sorted(k for k in state.keys() | other.keys()
                                           if k not in state or k not in other or state[k] != other[k])
    groups = {key: {"writer-"+key, key+"-edited"} for key in ("grid", "pictures", "anchors", "columns", "citations")}
    groups["pagination"] = set(PAGINATION_CASES)
    for group, names in groups.items():
        assert names - failed.keys() == left[group].keys(), group
        assert names - blocked.keys() == right[group].keys(), group
        for name in sorted(names):
            pdf = name + ("-lo.pdf" if group == "pagination" else ".pdf")
            source = digest(first/(name+".docx"))
            assert source == digest(second/(name+".docx")), name
            for i, (folder, data) in enumerate(((first, left), (second, right))):
                if name not in data[group]:
                    continue
                item = data[group][name]
                assert source == item["sha256"] and digest(folder/pdf) == item["pdf_sha256"], (folder, name)
                if group == "pagination":
                    check_pagination(folder/pdf, name, result["pagination"][i], result["unexpected"][i])
            if name in failed or name in blocked:
                continue
            a, b = left[group][name], right[group][name]
            result["files"][name] = compare_case(first, second, pdf, a, b)
    if any(result["unexpected"]):
        result["result"] = "incomplete"
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("other", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--verify", action="store_true")
    parser.add_argument("--downloads", action="store_true", help="compare a browser readback group")
    parser.add_argument("--program", type=Path, help="collect downloads in a new folder using this program directory")
    args = parser.parse_args()
    if args.program and (args.verify or not args.downloads):
        parser.error("--program requires --downloads without --verify")
    if not __debug__:
        parser.error("Review requires Python assertions")
    measured = (compare_downloads(args.baseline, args.other, args.program) if args.downloads
                else compare(args.baseline, args.other))
    result = json.loads(json.dumps(measured))
    if args.verify:
        assert json.loads(args.output.read_bytes()) == result, "inconsistent Writer comparison"
    else:
        with args.output.open("x", encoding="utf8") as out:
            json.dump(result, out, indent=2)
    print(result["versions"], len(result["files"]), "prints, changes:",
          [name for name, row in result["files"].items() if row["changes"] or row["model"]])
    if args.downloads:
        return
    for version, readings in zip(result["versions"], result["pagination"], strict=True):
        matched = sum(row["result"] == "matched" for row in readings.values())
        print(version, matched, "matched,", len(readings)-matched, "diverged")
    if any(result["failed"]):
        print("Incomplete pairs:", [sorted(f) for f in result["failed"]])
    if any(result["unexpected"]):
        print("Unrecognized outputs:", [sorted(f) for f in result["unexpected"]])
    print("Changed revision states:", [k for k, v in result["revisions"].items() if v])
    if result["result"] == "incomplete":
        raise SystemExit(3)


if __name__ == "__main__":
    main()
