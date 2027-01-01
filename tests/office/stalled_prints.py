"""Recheck isolated Writer timeouts and single-variable DOCX controls."""
import argparse
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from parallel_readback import parallel_variants, perturb, read_note_parts, writer_parallel
from schema.verify import sdk, check_sdk
from writer_versions import PAGINATION_CASES, SCRIPTS, digest, read, verify_lifecycle

TRACE = SCRIPTS/"trace-table-print.py"


def controls(stem, data):
    first = PAGINATION_CASES[stem]
    variants = (parallel_variants(data, stem, first) if stem.endswith("-edited")
                else ((key, raw) for key, raw in perturb(data) if key in ("order", "sparse-ascending")))
    for variant, raw in variants:
        if variant == "control":
            continue
        if not stem.endswith("-edited"):
            writer_parallel.source(read_note_parts(raw, 3), stem, first)
        yield stem+"-"+variant, raw


def run(program, source, target, paginate):
    command = [program/"python.exe", "-B", TRACE, program/"soffice.com", target, source]
    if paginate:
        command.append("--paginate")
    with target.with_suffix(".log").open("xb") as stream:
        result = subprocess.run(command, stdout=stream, stderr=subprocess.STDOUT)
    target.with_suffix(".exit").write_text(str(result.returncode), encoding="utf8")


def inspect(source, target, stem, version, paginate):
    steps = target/"steps.json"
    log = target.with_suffix(".log")
    code = int(target.with_suffix(".exit").read_text(encoding="utf-8-sig"))
    data = json.loads(steps.read_bytes())
    assert data["runner"] == digest(SCRIPTS/"check-writer-revisions-lo.py")
    assert data["paginate"] == paginate
    events = data["events"]
    assert [e["ms"] for e in events] == sorted(e["ms"] for e in events)
    assert events[1]["version"] == version and events[2]["sha256"] == digest(source)
    stages = [e["stage"] for e in events]
    sequence = ["startup", "connected", "open"]
    if paginate:
        sequence.extend(["paginate", "last_page"])
    sequence += ["print", "written", "close", "closed", "reaped"]
    for event in events:
        if "file" in event:
            expected = source.stem+".pdf" if event["stage"] == "written" else source.name
            assert event["file"] == expected
    prefix = "LibreOffice lifecycle "
    records = [json.loads(line[len(prefix):]) for line in log.read_text(encoding="utf-8-sig").splitlines()
               if line.startswith(prefix)]
    row = dict(source=digest(source), steps=digest(steps), log=digest(log), exit=code)
    if code:
        assert data["result"] == "incomplete"
        completed = stages[:stages.index("failed")] if "failed" in stages else stages
        assert sequence[:len(completed)] == completed and completed[-1] in ("open", "paginate", "print")
        assert records[0]["stage"] == "connected" and records[-1]["stage"] == "reaped"
        assert all(r["launcher"] == records[0]["launcher"] and r["sample"] == "table-print" for r in records)
        shutdown, = [r for r in records if r["stage"] == "shutdown"]
        assert not records[-1].get("members")
        if shutdown["timeout"] == source.name:
            row["timeout"] = completed[-1]
        else:
            assert not shutdown["timeout"] and "failed" in stages
            assert "bridge disposed" in events[stages.index("failed")]["error"].lower()
            assert any(r["stage"] == "disconnected" for r in records)
            row["disconnected"] = completed[-1]
        assert all(child["signalled"] for child in records[-1].get("children", ()))
        assert not (target/(source.stem+".pdf")).exists()
        row["elapsed_ms"] = shutdown["elapsed_ms"]-events[2]["ms"]
    else:
        assert data["result"] == "finished" and stages == sequence
        verify_lifecycle("table-print", records)
        pdf = target/(source.stem+".pdf")
        assert digest(pdf) == events[stages.index("written")]["sha256"]
        row.update(pdf=digest(pdf), elapsed_ms=events[-2]["ms"]-events[2]["ms"],
                   layout=writer_parallel.contents(pdf.read_bytes(), stem, PAGINATION_CASES[stem], libreoffice=True))
    if "last_page" in stages:
        last = events[stages.index("last_page")]
        row.update(cursor_pages=last["pages"], pagination_ms=last["ms"]-events[stages.index("paginate")]["ms"])
    return row


def collect(folder, output, program, dotnet, verify):
    data, _, failed = read(folder)
    assert failed, "No failed documents"
    jobs = {}
    sources = []
    for stem in failed:
        source = folder/(stem+".docx")
        sources.append(source)
        for variant in ("direct", "paginate"):
            jobs[stem+"-"+variant] = (source, stem, variant == "paginate")
        for label, raw in controls(stem, source.read_bytes()):
            path = output/(label+".docx")
            if program:
                path.write_bytes(raw)
            assert path.read_bytes() == raw, path
            sources.append(path)
            jobs[label] = (path, stem, False)
    schema = output/"schema.json"
    if verify:
        checks = json.loads(schema.read_bytes())
    else:
        with TemporaryDirectory(dir=output) as temp:
            checks = sdk(dotnet, Path(temp), sources)
        schema.write_text(json.dumps(checks, indent=2), encoding="utf8")
    for path, item in zip(sources, checks, strict=True):
        assert item["name"] == path.name and item["sha256"] == digest(path)
        assert not item["strict"] and not check_sdk(item), path
    report = dict(reader=data["version"], schema=digest(schema), jobs={})
    for name, (src, stem, paginate) in jobs.items():
        target = output/name
        if program:
            run(program, src, target, paginate)
        row = inspect(src, target, stem, data["version"], paginate)
        report["jobs"][name] = row
        print(name, row.get("timeout") or row.get("disconnected") or "printed", row["elapsed_ms"], flush=True)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--dotnet", default="dotnet")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--program", type=Path, help="Capture with this LibreOffice program directory")
    mode.add_argument("--verify", action="store_true", help="Replay the recorded comparison offline")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions required")
    if args.program:
        args.output.mkdir()
    summary = args.output/"stalls.json"
    if not args.verify and summary.exists():
        raise FileExistsError(summary)
    result = collect(args.archive, args.output, args.program, args.dotnet, args.verify)
    if args.verify:
        assert result == json.loads(summary.read_bytes()), "inconsistent stalled print evidence"
    else:
        summary.write_text(json.dumps(result, indent=2), encoding="utf8")
    if any(row["exit"] for row in result["jobs"].values()):
        raise SystemExit(3)


if __name__ == "__main__":
    main()
