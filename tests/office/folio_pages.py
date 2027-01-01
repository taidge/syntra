"""Isolate page-number restarts, blank pages and conditional field caches."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory
from xml.sax.saxutils import escape
from zipfile import ZipFile

import pymupdf
from repacked_pages import FIXTURES, convert, digest
from schema.verify import sdk, check_sdk
from print_probes import print_probes

sys.path.insert(0, str(FIXTURES.parent))
from writer_folios import check_pages, source


def read_pages(path, restart, arabic):
    pages = []
    with pymupdf.open(path) as pdf:
        for page in pdf:
            text = "".join(page.get_text().split())
            if not text:
                assert page.number == 3 and restart and page.get_pixmap().is_unicolor
                pages.append(None)
                continue
            match = re.fullmatch(r"P\[([IV0-9]+)\]/([IV0-9]+)-S(\d*)!F(\d+)\+([ivx]+)\.(\w+)", text)
            assert match, (path, text)
            pages.append(match.groups())
    content = [p for p in pages if p]
    assert [p[-1] for p in content] == ["First", "Second", "Third", "Fourth", "Fifth"]
    assert [(p[0],p[3],p[4]) for p in content] == [
        ("III","3","iii"), ("IV","4","iv"), ("V","5","v"),
        *([("11","11","xi"),("12","12","xii")] if restart else [("6","6","vi"),("7","7","vii")])]
    total = content[-1][1]
    assert total in (("5","6") if restart else ("5",))
    first = total if arabic else {"5":"V","6":"VI"}[total]
    assert [p[1] for p in content] in ([first]*3+[total]*2,[total]*5)
    counts = [p[2] for p in content]
    difference = None
    if counts == ["996"]*5:
        difference = "cached_sectionpages"
    elif counts == [""]*5:
        difference = "missing_sectionpages"
    else:
        assert counts == ["3"]*3+["2"]*2 or (restart and total=="6" and counts == ["4"]*3+["2"]*2)
    return dict(pdf=digest(path), pages=pages, total=int(total), difference=difference)


def condition_probes(folder, output):
    # Change only the running parts. Keep the five pages, default numbering
    # and section lengths 3+2 identical across the cache experiment.
    base = folder/"folio-conditional.docx"
    assert base.read_bytes() == source("folio-conditional")
    cases = {
        "middle": ('{MIDDLE} = 1 "Y" "N"', list("NYYYN")),
        "parity": ('{PARITY} = 1 "Y" "N"', list("YNYNY")),
        "remaining": ('{REMAINING} > 0 "Y" "N"', list("YYYYN")),
        "constant": ('1 = 1 "Y" "N"', ["Y"]*5),
        "page": ('{PAGE} = 1 "Y" "N"', list("YNNNN")),
        "total": ('{PAGE} = {NUMPAGES} "Y" "N"', list("NNNNY")),
        "section": ('{SECTIONPAGES} > 2 "Y" "N"', list("YYYNN")),
        "branch": ('1 = 1 "Y{PAGE}" "N"', ["Y1","Y2","Y3","Y4","Y5"]),
        "both": ('{PAGE} = 1 "Y{NUMPAGES}" "N"', ["Y5","N","N","N","N"]),
    }
    formulas = {
        "MIDDLE": "=AND({PAGE}>1,{PAGE}<{NUMPAGES})",
        "PARITY": "=MOD({PAGE},2)",
        "REMAINING": "={NUMPAGES}-{PAGE}",
    }
    for cached in (False, True):
        def field(code, result):
            parts = ['<w:r><w:fldChar w:fldCharType="begin"/></w:r>']
            for part in re.split(r"({[A-Z]+})", code):
                if part.startswith("{"):
                    name = part[1:-1]
                    parts.append(field(formulas.get(name, name), "996"))
                elif part:
                    parts.append(f'<w:r><w:instrText xml:space="preserve">{escape(part)}</w:instrText></w:r>')
            if cached:
                parts.append('<w:r><w:fldChar w:fldCharType="separate"/></w:r>')
                parts.append(f'<w:r><w:t>{result}</w:t></w:r>')
            parts.append('<w:r><w:fldChar w:fldCharType="end"/></w:r>')
            return "".join(parts)

        for case, (condition, expected) in cases.items():
            path = output/f"if-{case}-cache-{int(cached)}.docx"
            with ZipFile(base) as src, ZipFile(path, "w") as dest:
                for entry in src.infolist():
                    data = src.read(entry)
                    if entry.filename in ("word/Head.xml","word/Foot.xml"):
                        if entry.filename == "word/Head.xml":
                            runs = ('<w:r><w:t>[</w:t></w:r>' + field("IF "+condition, "991")
                                    + '<w:r><w:t>]</w:t></w:r>')
                        else:
                            runs = '<w:r><w:t>F</w:t></w:r>'+field("PAGE", "998")
                        head, rest = data.decode().split("</w:pPr>")
                        data = (head+"</w:pPr>"+runs+"</w:p>"+rest.split("</w:p>")[1]).encode()
                    dest.writestr(entry,data)
            yield path, ["["+s+"]" for s in expected]


def read_condition(path, expected):
    with pymupdf.open(path) as pdf:
        headers = ["".join(s["text"] for b in p.get_text("dict")["blocks"]
                           for l in b.get("lines",[]) for s in l["spans"] if s["bbox"][3] < 58)
                   for p in pdf]
        # Even a divergent consumer must keep every body line and the
        # independent PAGE footer, and actually draw the reported labels.
        labels = [(h, b, "F"+str(i)) for i, (h,b) in enumerate(
            zip(headers, ("First","Second","Third","Fourth","Fifth"), strict=True),1)]
        check_pages(pdf, labels, False, fields=True)
    return dict(pdf=digest(path), expected=expected, observed=headers,
                result="matched" if headers == expected else "different")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("folder", type=Path)
    parser.add_argument("--dotnet", default="dotnet")
    parser.add_argument("--require-match", action="store_true")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions required")
    folder = args.folder.resolve()
    output = folder/"folio-pages"
    output.mkdir()
    version = subprocess.check_output([args.soffice,"--version"],timeout=30).decode().strip()
    assert version.startswith("LibreOffice ")
    report = dict(version=version, result="incomplete", files={}, script=digest(Path(__file__)))
    summary = output/"comparison.json"
    summary.write_text(json.dumps(report),encoding="utf8")
    assert (folder/"folio-fields.docx").read_bytes() == source("folio-fields")
    probes = dict(condition_probes(folder, output))
    report["syntra"] = print_probes(output, probes)
    paths = {}
    for restart in (False,True):
        for arabic in (False,True):
            path = output/f"restart-{int(restart)}-arabic-{int(arabic)}.docx"
            path.write_bytes(source("folio-fields", restart=restart, arabic=arabic))
            paths[path] = (restart,arabic)
    with TemporaryDirectory(dir=folder.parent) as tmp:
        files = [*paths, *probes, *(output/"syntra"/name.name for name in probes)]
        checks = sdk(args.dotnet, Path(tmp), files)
        assert len(checks) == len(files)
        for row in checks:
            assert not check_sdk(row) and not row["strict"], row
        report["sdk"] = checks
        for mode, fmt in [("default","pdf"), ("all",'pdf:writer_pdf_Export:{"IsSkipEmptyPages":{"type":"boolean","value":"false"}}')]:
            dest = output/mode
            dest.mkdir()
            inputs = [*paths, *probes] if mode=="default" else list(paths)
            convert(args.soffice, Path(tmp), dest, inputs, output_format=fmt)
            if mode=="default":
                report["conditions"] = {
                    path.name: dict(docx=digest(path), **read_condition(dest/path.with_suffix(".pdf").name, expected))
                    for path,expected in probes.items()
                }
            for path, flags in paths.items():
                row = report["files"].setdefault(path.name, dict(docx=digest(path)))
                row[mode] = read_pages(dest/path.with_suffix(".pdf").name, *flags)
    for path,expected in probes.items():
        data = {"docx":digest(output/"syntra"/path.name)}
        for phase in ("original","reopened"):
            pdf = output/"syntra"/(path.stem+"-"+phase+".pdf")
            data[phase] = read_condition(pdf,expected)
            assert data[phase]["result"]=="matched", (path,phase,data)
        report["conditions"][path.name]["syntra"] = data
    for name, row in report["files"].items():
        a, b = row["default"], row["all"]
        assert [p for p in a["pages"] if p] == [p for p in b["pages"] if p]
        assert b["total"] == len(b["pages"])
        print(name, len(a["pages"]), len(b["pages"]), b["pages"][0][:3], b["difference"])
    different = any(row["all"]["difference"] for row in report["files"].values())
    for name,row in report["conditions"].items():
        print(name, row["result"], row["observed"])
        different |= row["result"] == "different"
    report["result"] = "different" if different else "matched"
    summary.write_text(json.dumps(report,indent=2),encoding="utf8")
    if args.require_match and report["result"] != "matched":
        raise SystemExit(1)


if __name__ == "__main__":
    main()
