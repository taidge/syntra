"""Run the same production Writer PDF round trip for isolated DOCX experiments."""
import argparse
import json
import os
import re
from pathlib import Path
import subprocess
import sys

from tempfile import TemporaryDirectory

from repacked_pages import convert, digest, pages

ROOT = Path(__file__).resolve().parents[2]
COMMAND = ["cargo", "test", "--locked", "--workspace", "--features", "syntra-frontend/ssr",
           "--test", "writer_print_probes", "print_docx_probes", "--", "--ignored", "--exact", "--show-output"]


def evidence(folder):
    log = folder/"syntra.log"
    lines = log.read_text(encoding="utf8").splitlines()
    assert "test print_docx_probes ... ok" in lines
    attempts = {p.stem: {"original": 0, "reopened": 0} for p in folder.glob("*.docx")}
    passes = {name: dict(counts) for name, counts in attempts.items()}
    elapsed_ms = {name: {} for name in attempts}
    for line in lines:
        timing = re.search(r"PDF render finished elapsed_ms=(\d+)\b", line)
        event = re.search(r"pdf_renderer: PDF browser (exited|stopped) prepare_ms=", line)
        if not (event or timing):
            continue
        match = re.search(r'print_probe\{fixture="([a-z0-9-]+)" phase="(original|reopened)"\}', line)
        assert match and match[1] in attempts, "missing print context: " + line
        name, phase = match.groups()
        if timing:
            assert phase not in elapsed_ms[name], ("duplicate render",name,phase)
            elapsed_ms[name][phase] = int(timing[1])
            continue
        attempts[name][phase] += 1
        # Deferred cleanup can log a stopped process after its replacement.
        # Only the successful browser completed a layout pass.
        if event[1] == "exited":
            passes[name][phase] += 1
        else:
            assert re.search(r"\brestart=true\b",line), ("incomplete print", name, phase)
    assert passes and all(all(row.values()) for row in passes.values()), passes
    assert all(elapsed_ms[name].keys()==row.keys() for name,row in passes.items()), elapsed_ms
    return dict(command=COMMAND, log=digest(log), attempts=attempts, passes=passes, elapsed_ms=elapsed_ms,
                test=digest(ROOT/"crates/server/tests/writer_print_probes.rs"))


def print_probes(folder, paths):
    assert set(folder.glob("*.docx")) == set(paths)
    with (folder/"syntra.log").open("xb") as stream:
        subprocess.run(COMMAND, cwd=ROOT, check=True, stdout=stream, stderr=subprocess.STDOUT,
                       env={**os.environ, "SYNTRA_OFFICE_OUTPUT":str(folder.resolve())})
    return evidence(folder)


def checked_inputs(folder, checks, cases, fixture, check_package):
    from schema.verify import check_sdk

    inputs = [(stage, directory, name) for stage, directory in
              (("original", folder), ("reopened", folder/"syntra")) for name in cases]
    for (stage, directory, name), check in zip(inputs, checks, strict=True):
        path = directory/(name+".docx")
        if stage == "original":
            assert path.read_bytes() == fixture(name)
        assert check["name"] == path.name and check["sha256"] == digest(path)
        assert not check_sdk(check)
        check_package(path)
        yield stage, directory, name, check["sha256"]


def observation(folder, checks, version, cases, fixture, check_package, measure, skip_native):
    report = dict(reader=version, syntra=evidence(folder), sdk=checks, cases={})
    for stage, directory, name, _ in checked_inputs(folder, checks, cases, fixture, check_package):
        pdf = folder/"syntra"/f"{name}-{stage}.pdf"
        case = report["cases"].setdefault(name, {})
        case[stage] = dict(sha256=digest(pdf), **measure(name, pdf))
        if stage == "reopened":
            assert case["original"]["anchors_pt"] == case[stage]["anchors_pt"], name
        if name not in skip_native:
            native = directory/(name+".pdf")
            case["lo_"+stage] = dict(sha256=digest(native), **measure(name, native, native=True))
    return report


def check_pages(folder, cases):
    for case in cases:
        before = pages(folder/f"{case}-original.pdf")
        after = pages(folder/f"{case}-reopened.pdf")
        assert len(before) == len(after), (case, "page count changed after save")
        for i, (a, b) in enumerate(zip(before, after, strict=True), 1):
            for key in a:
                assert a[key] == b[key], (case, i, key, "changed after save")


def reject_controls(folder, controls, measure, verify):
    import pymupdf

    cases, damage, check_failure = controls
    dest = folder/"controls"
    if not verify:
        dest.mkdir()
    rejected = {}
    for name, case in cases.items():
        path = dest/(name+".pdf")
        if not verify:
            with pymupdf.open(folder/"syntra"/f"{case}-original.pdf") as pdf:
                damage(name, pdf)
                pdf.save(path)
        try:
            measure(case, path)
        except AssertionError as error:
            check_failure(name, path, error)
            rejected[name] = digest(path)
        else:
            raise AssertionError("Accepted damaged print: "+name)
    return rejected


def convert_group(soffice, base, paths, skip, isolated, *, output=None):
    # Slow inputs get a separate process, deadline and private profile.
    assert set(isolated) <= {p.stem for p in paths} - set(skip)
    batch = [p for p in paths if p.stem not in skip and p.stem not in isolated]
    if batch:
        convert(soffice, base, output or batch[0].parent, batch)
    for path in paths:
        if path.stem in isolated:
            with TemporaryDirectory(dir=base) as profile:
                convert(soffice, Path(profile), output or path.parent, [path], timeout=isolated[path.stem])


def page_values(page):
    # Font ascent metadata changes the span bbox even for identical baselines.
    # Keep exact text, measured glyph origins and raster changes independent.
    data = page.get_text("rawdict", flags=0)
    glyphs = [(char["c"], span["font"], round(span["size"], 2), span["color"],
               *(round(v, 2) for v in char["origin"]))
              for block in data["blocks"] for line in block.get("lines", ())
              for span in line["spans"] for char in span["chars"] if char["c"].strip()]
    return dict(size=list(page.rect), words=page.get_text().split(), glyphs=glyphs,
                pixels=page.get_pixmap().digest.hex())


def compare_prints(before, after):
    import pymupdf
    from itertools import zip_longest

    changes = {}
    with pymupdf.open(before) as original, pymupdf.open(after) as other:
        assert original.is_pdf and other.is_pdf and len(original) and len(other), (before, after)
        for index, (a, b) in enumerate(zip_longest(original, other), 1):
            if a is None or b is None:
                changes.setdefault("pages", []).append(index)
                continue
            left, right = page_values(a), page_values(b)
            for key in left:
                if left[key] != right[key]:
                    changes.setdefault(key, []).append(index)
        return dict(original_pages=len(original), other_pages=len(other), changes=changes)


def compare_reader(args, folder, baseline, limits, measure):
    """Use only the checked DOCX files. Never reprint or overwrite the baseline."""
    dest = args.other_reader.resolve()
    report = dest/"comparison.json"
    if args.verify:
        saved = json.loads(report.read_bytes())
        version = saved["reader"]
    else:
        version = subprocess.check_output([args.soffice, "--version"], timeout=30).decode().strip()
    if not version.startswith("LibreOffice ") or version == baseline["reader"]:
        raise ValueError(f"Expected another LibreOffice build, got {version}")
    result = dict(baseline=digest(folder/"report.json"), source_reader=baseline["reader"],
                  reader=version, files={})
    if not args.verify:
        dest.mkdir()
    for stage, source in (("original", folder), ("reopened", folder/"syntra")):
        key = "lo_"+stage
        inputs = [source/(case+".docx") for case, row in baseline["cases"].items() if key in row]
        output = dest/stage
        if not inputs:
            raise ValueError("No measured LibreOffice inputs")
        if not args.verify:
            output.mkdir()
            with TemporaryDirectory(dir=dest) as tmp:
                convert_group(args.soffice, Path(tmp), inputs, (), limits, output=output)
        assert {p.stem for p in output.glob("*.pdf")} == {p.stem for p in inputs}, output
        for path in inputs:
            pdf = output/path.with_suffix(".pdf").name
            reference = path.with_suffix(".pdf")
            name = stage+"/"+path.stem
            result["files"][name] = dict(docx=digest(path), baseline_pdf=digest(reference),
                                         pdf=digest(pdf), **compare_prints(reference, pdf))
            if measure:
                result["files"][name]["reading"] = measure(path.stem, pdf, native=True)
    if args.verify:
        assert result == saved, (report, "inconsistent reader comparison")
    else:
        report.write_text(json.dumps(result, indent=2), encoding="utf8")
    files = result["files"]
    print(version, len(files), "files, changed pages:",
          {k: v["changes"] for k, v in files.items() if v["changes"]})


def compare(cases, fixture, check_package, measure, *, skip_native=(), isolated=None,
            controls=None, check_prints=None, max_passes=None, word_edits=None, word_expectations=None,
            measure_other=False):
    if not __debug__:
        raise RuntimeError("Print comparison requires assertions")
    if sys.argv[1:2] == ["--fixture"]:
        sys.stdout.buffer.write(fixture(sys.argv[2]))
        return
    if sys.argv[1:2] == ["--word-inputs"]:
        folder = Path(sys.argv[2])
        report = json.loads((folder/"report.json").read_text(encoding="utf8"))
        assert set(report["cases"]) == set(cases)
        inputs = checked_inputs(folder, report["sdk"], cases, fixture, check_package)
        samples = [dict(phase=phase, name=name, sha256=sha) for phase, _, name, sha in inputs]
        if word_expectations:
            for sample in samples:
                sample["expected"] = word_expectations(sample["name"])
        if word_edits:
            samples.extend(word_edits(folder))
        print(json.dumps(samples))
        return
    if sys.argv[1:2] == ["--word"]:
        pdf = Path(sys.argv[3])
        assert sys.argv[2] in cases
        options = {}
        if word_edits and sys.argv[4:] == ["--edited"]:
            options["edited"] = True
        elif sys.argv[4:]:
            raise ValueError("Unexpected Word options")
        print(json.dumps(dict(sha256=digest(pdf), **measure(sys.argv[2], pdf, **options))))
        return
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path)
    parser.add_argument("--soffice", default="soffice")
    parser.add_argument("--other-reader", type=Path, help="compare another LibreOffice build against a verified archive")
    parser.add_argument("--dotnet", default="dotnet")
    parser.add_argument("--verify", action="store_true", help="recheck archived inputs, logs and PDFs without printing")
    isolated = isolated or {}
    parser.set_defaults(slow_reader=[])
    if isolated:
        parser.add_argument("--slow-reader", action="append", choices=[*isolated, "all"],
                            help="also convert this slow LibreOffice sample in a private profile (repeatable)")
    args = parser.parse_args()
    limits = isolated if "all" in args.slow_reader else {k: isolated[k] for k in args.slow_reader}
    deferred = isolated.keys() - limits.keys()
    skip_native = set(skip_native) | deferred
    folder = args.folder.resolve()
    report_path = folder/"report.json"
    replay = args.verify or args.other_reader is not None
    if replay:
        saved_report = json.loads(report_path.read_text(encoding="utf8"))
        if saved_report.get("deferred_readers", []) != sorted(deferred):
            raise ValueError("Use the same --slow-reader setting as the archived run")
        checks, version = saved_report["sdk"], saved_report["reader"]
    else:
        from schema.verify import sdk

        folder.mkdir()
        paths = [folder/(name+".docx") for name in cases]
        for path in paths:
            path.write_bytes(fixture(path.stem))
        print_probes(folder, paths)
        saved = [folder/"syntra"/p.name for p in paths]
        version = subprocess.check_output([args.soffice, "--version"], timeout=30).decode().strip()
        with TemporaryDirectory(dir=folder.parent) as tmp:
            checks = sdk(args.dotnet, Path(tmp), paths + saved)
            for group in (paths, saved):
                convert_group(args.soffice, Path(tmp), group, skip_native, limits)
    report = observation(folder, checks, version, cases, fixture, check_package, measure, skip_native)
    if isolated:
        report["deferred_readers"] = sorted(deferred)
        if deferred:
            print("LibreOffice not checked:", ", ".join(sorted(deferred)))
    differences = sum(len(row.get("differences", [])) for case in report["cases"].values()
                      for stage, row in case.items() if stage.startswith("lo_"))
    if max_passes:
        for case, limit in max_passes.items():
            for phase, count in report["syntra"]["passes"][case].items():
                assert count <= limit, (case, phase, "print passes", count, limit)
    if check_prints:
        check_prints(folder/"syntra")
    if controls:
        report["controls"] = reject_controls(folder, controls, measure, replay)
    report["reader_differences"] = differences
    if replay:
        # Tuples in coordinates and dimensions are lists in the stored JSON.
        observed = json.loads(json.dumps(report))
        assert observed == saved_report, (report_path, "inconsistent evidence",
                                         [k for k in observed.keys() | saved_report.keys()
                                          if observed.get(k) != saved_report.get(k)])
    else:
        report_path.write_text(json.dumps(report, indent=2), encoding="utf8")
    if args.other_reader is not None:
        compare_reader(args, folder, saved_report, limits, measure if measure_other else None)
    print("Syntra passed:", ", ".join(cases), version, "reader differences:", differences)
