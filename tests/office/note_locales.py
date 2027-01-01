"""Compare actual Writer note labels under isolated LibreOffice locales."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory

import pymupdf

import browser_inputs as browser
from schema import verify as schema
from repacked_pages import convert, digest
import office_process

sys.path.insert(0, str(browser.FIXTURES.parent))
import writer_citations as notes


def downloads(report, folder, verify=False):
    inputs = browser.Inputs()
    data = json.loads(report.read_bytes())
    source = {"sha256": digest(report)}
    result = {}
    for spec, test, parents in browser.tests(data):
        project = test["projectName"]
        if browser.match_workflow(project, spec["title"]) != (project, "Writer inline notes"):
            continue
        inputs.collect(source, data["config"], spec, test, parents)
        [run] = test["results"]
        files = {name: browser.body(run["attachments"], name) for name in browser.CITATION_FILES}
        notes.verify(files)
        for variant in notes.SPELLING:
            name = f"citations-{variant}.docx"
            path = folder / (browser.BROWSERS[project] + "-" + name)
            if verify:
                assert path.read_bytes() == files[name], (name, "input changed")
            else:
                with path.open("xb") as stream:
                    stream.write(files[name])
            result[path] = variant
    assert inputs.expected == inputs.observed
    assert set(inputs.observed) == {(p, "Writer inline notes") for p in browser.BROWSERS}
    return result


def check_schema(docs, archive, dotnet, verify):
    # A DOCX can reopen and print the expected labels despite invalid numStart.
    # Reject it before treating another application's labels as evidence.
    paths = sorted(docs)
    if verify:
        rows = json.loads(archive.read_bytes())
    else:
        with TemporaryDirectory(dir=archive.parent) as tmp:
            rows = schema.sdk(dotnet, Path(tmp), paths)
    for path, row in zip(paths, rows, strict=True):
        assert (row["name"], row["sha256"]) == (path.name, digest(path)), path
        assert not schema.check_sdk(row) and not row["strict"], path
    if not verify:
        archive.write_text(json.dumps(rows, indent=2), encoding="utf8")


def observe(path, pdf, variant):
    with pymupdf.open(pdf) as doc:
        assert len(doc) == 1, pdf
        text = " ".join(doc[0].get_text().split())
    match = re.fullmatch(r"Heading EditHere!(.*?)After Cell(.*?)Middle(.*?)Tail Closing "
                         r"(.*?)LastNote (.*?)FirstNote (.*?)SecondNote", text)
    if not match:
        raise ValueError(f"Cannot locate all six markers in {pdf}: {text!r}")
    first, end, second, last_note, first_note, second_note = (s.strip() for s in match.groups())
    references = first, end, second
    bodies = first_note, last_note, second_note
    expected = notes.MARKERS[variant]
    matched = references == bodies == expected
    return dict(file=path.name, input_sha256=digest(path), pdf_sha256=digest(pdf), expected=expected,
                references=references, bodies=bodies, text=text, result="matched" if matched else "diverged")


def compare_labels(observations):
    """Report note mismatches separately from locale-dependent spellings."""
    pairs = {}
    misplaced = {}
    for variant, row in observations:
        name = row["file"]
        labels = list(zip(row["references"], row["bodies"], strict=True))
        positions = [i for i, (ref, body) in enumerate(labels, 1) if ref != body]
        if positions:
            misplaced[name] = positions
        pairs.setdefault(variant, {})[name] = labels
    different = {}
    for variant, group in pairs.items():
        assert set(group) == {f"{engine}-citations-{variant}.docx" for engine in browser.BROWSERS.values()}, group
        positions = [i for i, slots in enumerate(zip(*group.values(), strict=True), 1)
                     if len(set(slots)) > 1]
        if positions:
            different[variant] = positions
    return dict(reference_body=misplaced, between_browsers=different)


def convert_group(soffice, output, docs, locale):
    output.mkdir()
    with TemporaryDirectory(dir=output) as tmp:
        base = Path(tmp)
        office_process.create_profile(base, locale)
        convert(soffice, base, output, list(docs))


def compare_versions(baseline, current):
    assert baseline["version"] != current["version"], "expected distinct LibreOffice builds"
    assert baseline["locales"] == current["locales"], "different locale lists"
    old, new = baseline["rows"], current["rows"]
    assert old and old.keys() == new.keys(), "different sets of locale and document pairs"
    changed = []
    for key, row in old.items():
        other = new[key]
        assert row["input_sha256"] == other["input_sha256"], (key, "changed DOCX")
        if row["references"] != other["references"] or row["bodies"] != other["bodies"]:
            changed.append(key)
    return dict(baseline=baseline["version"], reader=current["version"], compared=len(old),
                baseline_diverged=sum(row["result"] == "diverged" for row in old.values()), changed=changed)


def check_archive(root, report, regions, capture=None):
    verify = capture is None
    results = root / "observations.jsonl"
    summary = root / "manifest.json"
    if verify:
        manifest = json.loads(summary.read_bytes())
        version = manifest["version"]
    else:
        root.mkdir()
        version = subprocess.check_output([capture.soffice, "--version"], timeout=30).decode().strip()
    assert version.startswith("LibreOffice "), version
    docs = downloads(report, root, verify)
    assert set(root.glob("*.docx")) == set(docs), "unexpected documents"
    packages = root / "schema.json"
    check_schema(docs, packages, None if verify else capture.dotnet, verify)
    if verify:
        assert {p.name for p in root.iterdir() if p.is_dir()} == set(regions), "unexpected locales"
    rows = {}
    for locale in regions:
        output = root / locale
        if not verify:
            convert_group(capture.soffice, output, docs, locale)
        assert {p.stem for p in output.glob("*.pdf")} == {p.stem for p in docs}, locale
        observations = []
        for path, variant in docs.items():
            observation = observe(path, output / (path.stem + ".pdf"), variant)
            row = dict(locale=locale, version=version, **observation)
            observations.append((variant, observation))
            rows[locale, path.name] = row
        matched = sum(row["result"] == "matched" for _, row in observations)
        print(locale, matched, "/", len(docs), "matched", compare_labels(observations), flush=True)
    encoded = "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows.values()).encode("utf8")
    if verify:
        assert results.read_bytes() == encoded, "inconsistent observations"
    else:
        results.write_bytes(encoded)
    evidence = dict(version=version, locales=regions, report=digest(report),
                    schema=digest(packages), observations=digest(results), documents=len(docs))
    if verify:
        assert evidence == manifest, "inconsistent manifest"
    else:
        summary.write_text(json.dumps(evidence, indent=2), encoding="utf8")
    return dict(evidence, rows=rows)


def main():
    if not __debug__:
        raise RuntimeError("Note checks require Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("report", type=Path, help="Playwright JSON for both Writer inline notes tests")
    parser.add_argument("output", type=Path, help="new evidence directory")
    locales = tuple(dict.fromkeys(["en-US", *(
        tag for spec in notes.SPELLING.values() for tag in spec[:2] if "-" in tag)]))
    parser.add_argument("--locales", nargs="+", choices=locales, default=locales)
    parser.add_argument("--dotnet", default="dotnet", help="Open XML SDK build host for capture")
    parser.add_argument("--verify", action="store_true", help="recheck all archived inputs and PDFs offline")
    parser.add_argument("--against", type=Path, nargs=2, metavar=("ARCHIVE", "REPORT"),
                        help="compare the six labels with a prior build on identical downloads")
    args = parser.parse_args()
    if args.against and not args.verify:
        parser.error("--against requires --verify")
    regions = list(dict.fromkeys(args.locales))
    current = check_archive(args.output.resolve(), args.report, regions, None if args.verify else args)
    if args.against:
        baseline = check_archive(*args.against, regions)
        print(json.dumps(compare_versions(baseline, current)))


if __name__ == "__main__":
    main()
