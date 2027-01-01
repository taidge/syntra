"""Measure LibreOffice vertical field positions separately from DOCX preservation."""
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from body_tabs import vertical_print
from repacked_pages import convert, digest, labels
from vertical_tabs import MODES, TEXT, W, check

SOURCES = ("writer-vertical-tabs.docx", "vertical-tabs-edited.docx")


def reopened(path, texts):
    with ZipFile(path) as archive:
        root = ET.fromstring(archive.read("word/document.xml"))
    body = root.find(W+"body")
    assert body.find(f"{W}p/{W}pPr/{W}sectPr/{W}textDirection").get(W+"val") == "tbRl"
    for p, expected in zip(body.iter(W+"p"), texts, strict=True):
        text = "".join("\t" if t.tag == W+"tab" else t.text or ""
                       for r in p.findall(W+"r") for t in r if t.tag in (W+"tab", W+"t"))
        assert text == expected, (text, expected)
        stops = [(t.get(W+"val"), t.get(W+"pos")) for t in p.findall(f"{W}pPr/{W}tabs/{W}tab")
                 if t.get(W+"val") != "clear"]
        assert stops == ([("left", "1920")] if "\t" in expected else []) + [("decimal", "4320")]
    directions = [cell.find(f"{W}tcPr/{W}textDirection") for cell in body.iter(W+"tc")]
    modes = [t.get(W+"val") if t is not None else None for t in directions]
    return [dict(cell=i, mode=mode, expected=expected)
            for i, (mode, expected) in enumerate(zip(modes, MODES, strict=True), 1) if mode != expected]


def observations(office):
    folder = office/"vertical-native"
    result = {}
    for name in SOURCES:
        edited = name == SOURCES[1]
        check((office/name).read_bytes(), edited)
        texts = [s.replace("One", "OneMore") if edited else s for s in TEXT]
        pdf = (folder/name).with_suffix(".pdf")
        layout = vertical_print(pdf.read_bytes(), texts, native=True, compare=True)
        if not edited:
            for label in labels(name):
                page = office/"repacked-pages"/(label+".pdf")
                assert vertical_print(page.read_bytes(), texts, native=True, compare=True) == layout
        result[name] = dict(input_sha256=digest(office/name), pdf_sha256=digest(pdf),
                            saved_sha256=digest(folder/name), layout=layout,
                            direction_changes=reopened(folder/name, texts))
    return result


def verify(office):
    record = json.loads((office/"vertical-native/results.json").read_bytes())
    assert record["version"] == json.loads((office/"repacked-pages.json").read_bytes())["version"]
    assert record["script"] == digest(Path(__file__))
    assert record["files"] == observations(office)
    return record


def probe(soffice, office):
    folder = office/"vertical-native"
    folder.mkdir()
    for fmt in ("pdf", "docx"):
        with TemporaryDirectory(dir=office.parent) as tmp:
            convert(soffice, Path(tmp), folder, [office/name for name in SOURCES], output_format=fmt)
    version = subprocess.check_output([soffice, "--version"], timeout=30).decode().strip()
    report = dict(version=version, script=digest(Path(__file__)), files=observations(office))
    (folder/"results.json").write_text(json.dumps(report, indent=2), encoding="utf8")
    for name, row in verify(office)["files"].items():
        print(name, row["layout"]["differences"], row["direction_changes"])


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Vertical readback requires assertions")
    probe(sys.argv[1], Path(sys.argv[2]).resolve(strict=True))
