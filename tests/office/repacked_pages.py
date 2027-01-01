"""Render paired OPC layouts in one isolated LibreOffice instance."""
from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

import pymupdf

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"e2e/tests"))
import office_process


FIXTURES = Path(__file__).resolve().parents[2]/"crates/export/tests/fixtures"
PAIRS = ("strict.docx", "strict.xlsx", "strict.pptx",
         "strict-logical.docx", "strict-units.docx", "strict-units.xlsx", "strict-units.pptx",
         "writer-typography.docx", "writer-grid.docx", "writer-body-tabs.docx", "writer-vertical-tabs.docx",
         "writer-row-heights.docx",
         "external-shared-rich.xlsx", "sparse-structure.xlsx", "external-rich-reordered.pptx", "paint-limits.pptx")


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def labels(name):
    # Include the extension to distinguish the Word, Excel and PowerPoint PDFs.
    slug = name.replace(".", "-")
    return ("source-" + slug, "variant-" + slug)


def pages(path):
    result = []
    pymupdf.TOOLS.mupdf_warnings()  # discard unrelated diagnostics from earlier PDFs
    with pymupdf.open(path) as pdf:
        for page in pdf:
            image = page.get_pixmap()
            assert not image.is_unicolor, (path, page.number, "blank")
            result.append(dict(size=list(page.rect), text=sha256(page.get_text().encode()).hexdigest(),
                               pixels=sha256(image.samples).hexdigest(),
                               warnings=pymupdf.TOOLS.mupdf_warnings().splitlines()))
    assert result, path
    return result


def compare(folder, inputs):
    results = {}
    for name in PAIRS:
        a, b = (folder/"repacked-pages"/(label + ".pdf") for label in labels(name))
        original, variant = pages(a), pages(b)
        assert len(original) == len(variant), name
        for i, (expected, actual) in enumerate(zip(original, variant), 1):
            for key in expected:
                assert expected[key] == actual[key], (name, i, key)
        results[name] = dict(source_sha256=inputs[name]["source_sha256"],
                             sha256=inputs[name]["sha256"], source_pdf=digest(a),
                             variant_pdf=digest(b), pages=original)
    return results


def evidence(folder, inputs):
    report = json.loads((folder/"repacked-pages.json").read_bytes())
    assert report["result"] == "passed" and report["version"].startswith("LibreOffice ")
    assert report["script"] == digest(Path(__file__))
    assert report["files"] == compare(folder, inputs)
    return report


def convert(soffice, base, output, copies, *, output_format="pdf", timeout=180):
    args = [soffice, "-env:UserInstallation="+(base/"profile").as_uri(), "--headless",
            "--convert-to", output_format, "--outdir", output, *copies]
    proc = office_process.start(args)
    try:
        code = proc.wait(timeout=timeout)
        if code:
            raise subprocess.CalledProcessError(code, args)
    except subprocess.TimeoutExpired as error:
        error.snapshot = proc.snapshot()
        print("Converter timed out:", error.snapshot, flush=True)
        raise
    finally:
        proc.close()


def render(soffice, folder):
    output = folder/"repacked-pages"
    output.mkdir()
    inputs = json.loads((folder/"rust-tests.json").read_bytes())["repacked"]
    version = subprocess.check_output([soffice, "--version"], timeout=30).decode().strip()
    assert version.startswith("LibreOffice "), version
    report = dict(result="incomplete", version=version, script=digest(Path(__file__)))
    path = folder/"repacked-pages.json"
    path.write_text(json.dumps(report), encoding="utf8")
    with TemporaryDirectory(dir=folder.parent) as tmp:
        base = Path(tmp)
        copies = []
        for name in PAIRS:
            for label, directory, key in zip(labels(name), (FIXTURES, folder/"repacked"), ("source_sha256", "sha256")):
                copy = base/(label + Path(name).suffix)
                shutil.copyfile(directory/name, copy)
                assert digest(copy) == inputs[name][key], copy
                copies.append(copy)
        convert(soffice, base, output, copies)
    report.update(files=compare(folder, inputs), result="passed")
    path.write_text(json.dumps(report, indent=2), encoding="utf8")
    print("Matched page dimensions, text and pixels for", len(PAIRS), "pairs in", version)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Page comparisons require assertions")
    render(sys.argv[1], Path(sys.argv[2]).resolve(strict=True))
