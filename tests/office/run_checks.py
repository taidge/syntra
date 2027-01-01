"""Run the independent Office checks on one workspace test output directory."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys
from time import monotonic
from uuid import uuid4

import rust_requirements

ROOT = Path(__file__).resolve().parents[2]
PHASES = ("files", "calc", "writer", "impress", "pages", "variants")


def require_writer_inputs(folder):
    # Writer opens the pagination downloads produced by the files phase.
    # Check the complete set before starting a LibreOffice session.
    manifest = folder / "pagination.json"
    hashes = json.loads(manifest.read_bytes()).get("sha256") if manifest.is_file() else None
    if not hashes:
        raise ValueError("Writer pagination is incomplete. Finish --phase files before --phase writer")
    cases = Path(__file__).with_name("writer-pagination.json")
    inputs = [cases, *(folder / (stem + ".docx") for stem in json.loads(cases.read_bytes()))]
    invalid = [p.name for p in inputs if not p.is_file() or sha256(p.read_bytes()).hexdigest() != hashes.get(p.name)]
    if invalid:
        raise ValueError("Missing or changed Writer inputs from --phase files: " + ", ".join(invalid))


def verify_lifecycle(action, events):
    count = 0
    launcher = None
    previous = -1
    stages = []
    children = {}
    for event in events:
        if event["sample"] != action or event["elapsed_ms"] < previous:
            raise ValueError(f"Invalid {action} event or time")
        previous = event["elapsed_ms"]
        stage = event["stage"]
        if launcher is None:
            launcher = event["launcher"]
            tracked = "members" in event
        if launcher != event["launcher"]:
            raise ValueError(f"Changed {action} launcher during shutdown")
        if tracked != ("members" in event) or tracked != ("children" in event):
            raise ValueError(f"Inconsistent {action} process tracking")
        if tracked:
            current = {p["pid"]: p.get("name") for p in event["children"]}
            if len(current) != len(event["children"]) or not children.items() <= current.items():
                raise ValueError(f"Lost or changed tracked {action} process")
            children = current
        if action == "playback" and stage in ("closing", "closed"):
            if (stages != ["connected"] or not tracked or event["status"] is not None
                    or not any(name == "soffice.bin" for name in children.values())
                    or any(child["signalled"] for child in event["children"] if child["name"] == "soffice.bin")):
                raise ValueError("Impress exited during document close")
            continue
        if stage == "shutdown" and (event.get("error") or event.get("timeout")):
            raise ValueError(f"Failed {action} session")
        if stage != "waiting":
            stages.append(stage)
        elif stages != ["connected", "shutdown", "accepted"]:
            raise ValueError(f"Unexpected wait during {action}")
        if stage == "reaped":
            if (stages != ["connected", "shutdown", "accepted", "reaped"] or event["status"] != 0
                    or (tracked and event.get("code") != 0)
                    or event.get("members") or any(not child["signalled"] for child in event.get("children", []))):
                raise ValueError(f"Unclean {action} process shutdown: {stages}")
            if any(child["name"] == "soffice.bin" and child["code"] != 0 for child in event.get("children", [])):
                raise ValueError(f"Nonzero {action} application exit")
            count += 1
            launcher, previous, stages = None, -1, []
            children.clear()
    if stages or not count or (action != "variants" and count != (2 if action == "smoke" else 1)):
        raise ValueError(f"Missing {action} shutdown evidence")


def verify_playback_session(events, expected, *, windowed=False):
    verify_lifecycle("playback", events)
    if events[0].get("windowed") is not windowed:
        raise ValueError("Unexpected playback mode")
    cases = events[0]["cases"]
    if not cases or len(set(cases)) != len(cases) or not set(expected) <= set(cases):
        raise ValueError("Unexpected playback cases")
    actions = [e for e in events if e["stage"] in ("closing", "closed")]
    if [(e["stage"], e["case"]) for e in actions] != [
            (stage, case) for case in cases for stage in ("closing", "closed")]:
        raise ValueError("Incomplete playback close sequence")
    for event in actions[1::2]:
        digest = event["evidence_sha256"]
        if not isinstance(digest, str) or len(digest) != 64 or set(digest) - set("0123456789abcdef"):
            raise ValueError("Invalid playback digest")
        if event["case"] in expected and expected[event["case"]] != digest:
            raise ValueError("Changed playback evidence")


def lifecycle_evidence(folder):
    """Revalidate the saved traces before joining the independent readings."""
    results = {}
    for phase, actions in (("calc", ["smoke", "calc"]), ("writer", ["review", "boundaries"]), ("impress", ["pages"]),
                           ("variants", ["variants", "external"])):
        report = json.loads((folder/f"checks-{phase}.json").read_bytes())
        if report["result"] != "passed" or any(step["exit"] for step in report["steps"]):
            raise ValueError(f"Failed {phase} phase")
        runs = [step for step in report["steps"] if "lifecycle" in step]
        for action, step in zip(actions, runs, strict=True):
            name = f"uno-{action}.jsonl"
            if step["lifecycle"] != name or step["command"][-1] != action:
                raise ValueError(f"Wrong {phase} lifecycle")
            data = (folder/name).read_bytes()
            events = [json.loads(line) for line in data.splitlines()]
            verify_lifecycle(action, events)
            results[action] = dict(sha256=sha256(data).hexdigest(),
                                   elapsed_ms=[e["elapsed_ms"] for e in events if e["stage"] == "reaped"])
    return results


def check_filters(args, run):
    import verify_filters
    folder = args.folder
    capture = "filter-reader-" + uuid4().hex
    run(args.uno_python, "-B", "e2e/tests/filter_probe.py", args.soffice, folder/capture)
    return verify_filters.comparison(folder, capture)


def check(args, phase):
    folder = args.folder
    report = folder / f"checks-{phase}.json"
    result = dict(result="running", steps=[])

    def save():
        report.write_text(json.dumps(result, indent=2), encoding="utf8")

    def run(*command, env=None):
        step = dict(command=list(map(str, command)))
        result["steps"].append(step)
        save()
        print("+", *command, flush=True)
        start = monotonic()
        try:
            step["exit"] = subprocess.run(command, cwd=ROOT, env=env).returncode
            if step["exit"]:
                raise SystemExit(step["exit"])
        finally:
            step["seconds"] = round(monotonic() - start, 3)

    def python(script, *params):
        run(sys.executable, "-B", script, *params)

    def uno(action, source=folder):
        trace = folder / f"uno-{action}.jsonl"
        trace.unlink(missing_ok=True)
        try:
            run(args.uno_python, "-B", "e2e/tests/check-writer-revisions-lo.py", args.soffice, source, action,
                env={**os.environ, "SYNTRA_UNO_LIFECYCLE": str(trace)})
        finally:
            result["steps"][-1]["lifecycle"] = trace.name
        verify_lifecycle(action, [json.loads(line) for line in trace.read_bytes().splitlines()])

    def cargo(suite, name, *flags):
        run("cargo", "test", "--locked", "--workspace", "--features", "syntra-frontend/ssr",
            "--test", suite, name, "--", "--ignored", *flags,
            env={**os.environ, "SYNTRA_OFFICE_OUTPUT": str(folder)})

    try:
        if phase == "files":
            python("crates/export/tests/verify_office_readers.py", folder)
            python("tests/office/reader_coverage.py", folder)
            python("tests/office/test_transition_masks.py", folder)
            python("scripts/test_pdf_exit.py")
            python("crates/export/tests/writer_pagination.py", folder)
            standards = ["--standards", args.standards] if args.standards else []
            python("tests/office/schema/verify.py", folder, "--dotnet", args.dotnet, *standards)
        elif phase == "calc":
            run(args.uno_python, "-B", "e2e/tests/check-uno-profile.py")
            uno("smoke", folder/"tracked-standard.docx")
            run(args.uno_python, "-B", "e2e/tests/check-office-watchdog.py", args.soffice, folder/"fields.csv")
            uno("calc", folder/"fields.csv")
            python("tests/office/test_series_scope.py")
            python("tests/office/test_filter_readback.py")
            python("tests/office/verify_filters.py", folder, "--fixtures")
            result["filters"] = check_filters(args, run)
            save()
            print("Calc filter readback:", json.dumps(result["filters"]), flush=True)
            python("crates/export/tests/verify_calc_print.py", folder)
            python("tests/office/test_office_comparison.py", folder, "calc")
            cargo("external_features", "calc_")
        elif phase == "writer":
            require_writer_inputs(folder)
            uno("review")
            python("crates/export/tests/writer_cases.py", folder)
            uno("boundaries")
            python("crates/export/tests/boundary_cases.py", folder)
            python("tests/office/test_writer_readback.py", folder)
        elif phase == "impress":
            uno("pages")
            python("e2e/tests/impress_pages.py", folder)
            python("tests/office/test_office_comparison.py", folder, "impress")
        elif phase == "pages":
            for script in ("repacked_pages", "logical_indents", "vertical_readback", "numbering_pages"):
                python(f"tests/office/{script}.py", args.soffice, folder)
            for script in ("probe_list_tabs", "probe_parity_fields"):
                python(f"tests/office/{script}.py", folder, "--soffice", args.soffice, "--dotnet", args.dotnet)
            for suite in ("row_groups", "nested_merges", "large_notes"):
                python(f"tests/office/probe_{suite}.py", folder/suite.replace("_", "-"),
                       "--soffice", args.soffice, "--dotnet", args.dotnet)
        elif phase == "variants":
            uno("variants")
            import external_requests
            controls = external_requests.check_observer()
            with external_requests.observe(folder/"variants", controls=controls) as address:
                cargo("maintenance_regressions", "libreoffice_variants_retain_verified_originals", "--exact")
                external_requests.probe(address, "/reader")
                uno("external", folder/"variants")
            import variant_evidence
            result["variants"] = variant_evidence.verify(folder)
        else:
            raise ValueError(phase)
    except BaseException as error:
        result.update(result="failed", error=str(error))
        raise
    else:
        result["result"] = "passed"
    finally:
        save()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, help="Output from run_rust_tests.py")
    parser.add_argument("--phase", choices=PHASES, help="Run just one phase (default: all in order)")
    parser.add_argument("--dotnet", default="dotnet")
    parser.add_argument("--standards", type=Path)
    if sys.platform == "win32":
        lo = Path(os.environ["ProgramFiles"])/"LibreOffice/program"
        python, soffice = lo/"python.exe", lo/"soffice.com"
    else:
        python, soffice = "/usr/bin/python3", "soffice"
    parser.add_argument("--uno-python", default=python)
    parser.add_argument("--soffice", default=soffice)
    options = parser.parse_args()
    options.folder = options.folder.resolve(strict=True)
    if options.standards:
        options.standards = options.standards.resolve()
    workspace = json.loads((options.folder/"rust-tests.json").read_bytes())
    if workspace["result"] != "passed":
        parser.error("Workspace test results are incomplete")
    try:
        rust_requirements.verify(workspace["suites"])
    except ValueError as error:
        parser.error(str(error))
    for phase in ([options.phase] if options.phase else PHASES):
        check(options, phase)
