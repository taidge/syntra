"""Time paired Writer conversions in one isolated UNO desktop."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import runpy
import time


def trace(soffice, output, files, *, paginate):
    runner = Path(__file__).with_name("check-writer-revisions-lo.py")
    verify = runpy.run_path(str(runner))["verify"]
    output.mkdir()
    start = time.monotonic()
    report = dict(result="incomplete", events=[], paginate=paginate,
                  runner=sha256(runner.read_bytes()).hexdigest())

    def record(stage, **info):
        report["events"].append(dict(stage=stage, ms=round((time.monotonic()-start)*1000), **info))
        # A native watchdog may have to terminate PyUNO without unwinding.
        tmp = output/"steps.tmp"
        tmp.write_text(json.dumps(report, indent=2), encoding="utf8")
        tmp.replace(output/"steps.json")

    def observe(load, option, toolkit, version):
        record("connected", version=version)
        for source in files:
            target = output/source.with_suffix(".pdf").name
            record("open", file=source.name, sha256=sha256(source.read_bytes()).hexdigest())
            failed = False
            doc = load(source, read_only=True)
            try:
                if paginate:
                    record("paginate", file=source.name)
                    doc.CurrentController.ViewCursor.jumpToLastPage()
                    record("last_page", file=source.name, pages=doc.CurrentController.PageCount)
                record("print", file=source.name)
                doc.storeToURL(target.as_uri(), (option("FilterName", "writer_pdf_Export"),))
                record("written", file=target.name, sha256=sha256(target.read_bytes()).hexdigest())
            except Exception as error:
                failed = True
                record("failed", error=str(error))
                raise
            finally:
                record("close", file=source.name)
                try:
                    doc.close(True)
                except Exception as cleanup:
                    record("close_failed", file=source.name, error=str(cleanup))
                    if not failed:
                        raise
            record("closed", file=source.name)

    record("startup")
    verify(soffice, output, "table-print", True, observe=observe)
    report["result"] = "finished"
    record("reaped")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("output", type=Path)
    parser.add_argument("source", type=Path, nargs="+")
    parser.add_argument("--paginate", action="store_true", help="Visit the last page before PDF export")
    args = parser.parse_args()
    if len({p.stem.casefold() for p in args.source}) != len(args.source):
        parser.error("Use distinct input names")
    trace(args.soffice, args.output.resolve(), [p.resolve(strict=True) for p in args.source], paginate=args.paginate)
