"""Collect or replay Writer observations on byte-identical browser attachments."""
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
from run_checks import verify_lifecycle

SCRIPTS = Path(__file__).resolve().parents[2]/"e2e/tests"
RUNNER = SCRIPTS/"check-writer-revisions-lo.py"


def digest(file):
    return sha256(file.read_bytes()).hexdigest()


def readback(folder, packages, sample, uno_python, soffice):
    record = folder/f"writer-{sample}.json"
    trace = folder/f"uno-{sample}.jsonl"
    bridge = trace.with_suffix(".bridge.json")
    receipt = trace.with_suffix(".exit.json")
    if uno_python and soffice:
        folder.mkdir(exist_ok=True)
        for old in (receipt, trace, bridge, record):
            old.unlink(missing_ok=True)
        for name, raw in packages.items():
            (folder/(name+".docx")).write_bytes(raw)
        if {p.stem for p in folder.glob("*.docx")} != set(packages):
            raise ValueError(f"Unexpected Writer input in {folder}")
        subprocess.run([uno_python, "-B", RUNNER, soffice, folder, sample], check=True,
                       env={**os.environ, "SYNTRA_UNO_LIFECYCLE":str(trace.resolve())})
    elif not record.is_file():
        raise ValueError(f"Missing {record}. Pass --uno-python and --soffice to collect it.")
    observed = json.loads(record.read_bytes())
    assert observed["result"]=="passed", (record,observed["position"],observed.get("error"))
    assert observed["driver_sha256"] == digest(SCRIPTS/"writer_downloads.py")
    assert observed["snapshot_sha256"] == digest(SCRIPTS/"writer_review.py")
    assert observed["version"] and observed["runner_sha256"] == digest(RUNNER)
    for name, raw in packages.items():
        assert (folder/(name+".docx")).read_bytes() == raw, name
    # A successful content snapshot precedes desktop shutdown. Only the
    # parent can attest that the reader also returned successfully.
    events = [json.loads(line) for line in trace.read_bytes().splitlines()]
    verify_lifecycle(sample, events)
    closed = json.loads(bridge.read_bytes())
    times = [event["observed_ns"] for event in events]
    if (closed["sample"] != sample or closed["pid"] != observed["pid"]
            or times != sorted(times) or not times[1] <= closed["disposed_ns"] <= times[-1]):
        raise ValueError(f"Inconsistent {sample} bridge disposal in {folder}")
    signatures = {path.name:digest(path) for path in (record, trace, bridge)}
    if uno_python and soffice:
        receipt.write_text(json.dumps(signatures, indent=2), encoding="utf8")
    elif not receipt.exists() or json.loads(receipt.read_bytes()) != signatures:
        raise ValueError(f"Missing or stale {sample} exit receipt in {folder}")
    return observed


def collect_layout(folder, reports, uno_python, soffice, *, original, attachment, check):
    """Reopen each exact browser download, including byte-identical ones."""
    from browser_inputs import BROWSERS
    files = {"original": original}
    for _, project, _, attachments in reports:
        name = BROWSERS[project]+"-edited"
        assert name not in files
        files[name] = attachments[attachment]
    assert len(files) == 1 + len(BROWSERS)
    observed = readback(folder, files, "breaks", uno_python, soffice)
    assert observed["observer_sha256"] == digest(SCRIPTS/"writer_breaks.py")
    assert observed["cases"].keys() == {stem+"-Open" for stem in files}
    cases = {}
    for stem, data in files.items():
        name = stem+"-Open"
        case = observed["cases"][name]
        assert case["sha256"] == sha256(data).hexdigest()
        pdf = (folder/(name+".pdf")).read_bytes()
        assert case["pdf_sha256"] == sha256(pdf).hexdigest()
        assert not case["before"]["changes"] and case["before"] == case["after"]
        cases[stem] = dict(docx_sha256=case["sha256"], pdf_sha256=case["pdf_sha256"],
                           differences=check(case["before"]["tree"], pdf, stem != "original"))
    return dict(version=observed["version"], cases=cases)


def verify_layout(reports, *, stem, original, check_docx, geometry, check_html, printed):
    from browser_inputs import BROWSERS
    from lxml import html
    check_docx(original, False)
    browsers = {}
    for _, project, report, files in reports:
        name = BROWSERS[project]
        assert report["browser"] == name and report["browser_version"] and name not in browsers
        assert files.keys() == {stem+"-edited.docx", stem+".html", stem+".pdf"}
        check_docx(files[stem+"-edited.docx"], True)
        assert report["stages"].keys() == {"initial", "changed", "reopened", "html"}
        for stage, sheets in report["stages"].items():
            geometry(sheets, stage)
        check_html(html.fromstring(files[stem+".html"].decode("utf8")))
        printed(files[stem+".pdf"])
        browsers[name] = dict(version=report["browser_version"], stages=report["stages"],
                              sha256={k:sha256(v).hexdigest() for k,v in files.items()})
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha256(original).hexdigest(), browsers=browsers)


def check_word_layout(stem, sample, source_file, pdf):
    from importlib import import_module
    if not __debug__:
        raise RuntimeError("Word layout verification requires assertions")
    if stem not in ("rotated-text", "vertical-flow"):
        raise ValueError(stem)
    if sample not in ("original.docx", "chromium-edited.docx", "firefox-edited.docx"):
        raise ValueError(sample)
    probe = import_module(stem.replace("-", "_"))
    edited = sample != "original.docx"
    data = source_file.read_bytes()
    if not edited:
        assert data == probe.source()
    probe.check_docx(data, edited)
    rendered = pdf.read_bytes()
    differences = probe.printed(rendered, edited=edited, native=True)
    return dict(stem=stem, sample=sample, input_sha256=sha256(data).hexdigest(),
                pdf_sha256=sha256(rendered).hexdigest(), differences=differences)


if __name__ == "__main__":
    import argparse
    cli = argparse.ArgumentParser()
    cli.add_argument("stem")
    cli.add_argument("sample")
    cli.add_argument("docx", type=Path)
    cli.add_argument("pdf", type=Path)
    args = cli.parse_args()
    print(json.dumps(check_word_layout(args.stem, args.sample, args.docx, args.pdf)))
