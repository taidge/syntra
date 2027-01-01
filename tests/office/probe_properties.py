"""Isolate dialect and part-path effects on LibreOffice extended property round trips."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import runpy
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT/"crates/export/tests/fixtures"
SCRIPTS = ROOT/"e2e/tests"
FILTERS = {"docx":"Office Open XML Text", "xlsx":"Calc MS Excel 2007 XML", "pptx":"Impress MS PowerPoint 2007 XML"}
DEFAULT = "docProps/app.xml"
MOVED = "metadata/properties.xml"
FIELDS = ("Manager", "Company", "Template", "PresentationFormat", "HyperlinkBase")


def describe(path):
    with ZipFile(path) as package:
        rels = ET.fromstring(package.read("_rels/.rels"))
        links = [r for r in rels if r.get("Type").endswith(("/extended-properties", "/extendedProperties"))]
        info = dict(sha256=sha256(path.read_bytes()).hexdigest(), part=None, properties={})
        if links:
            link, = links
            assert link.get("TargetMode", "Internal") == "Internal"
            info["part"] = link.get("Target").lstrip("/")
            root = ET.fromstring(package.read(info["part"]))
            for name in FIELDS:
                node = root.find("{*}"+name)
                if node is not None:
                    info["properties"][name] = node.text or ""
    return info


def relocate(source, target):
    old = describe(source)["part"]
    new = {MOVED: DEFAULT, DEFAULT: MOVED}[old]
    with ZipFile(source) as src, ZipFile(target, "x") as dst:
        for entry in src.infolist():
            name = entry.filename
            raw = src.read(entry)
            if name in ("_rels/.rels", "[Content_Types].xml"):
                assert raw.count(old.encode()) == 1
                raw = raw.replace(old.encode(), new.encode())
            dst.writestr(new if name == old else name, raw, compress_type=entry.compress_type)
    assert describe(target)["part"] == new


def mixed_controls(source, output):
    # Diagnostic inputs only. The main document stays Strict throughout.
    for label in ("relationship", "namespace", "both"):
        target = output/(label+"-"+source.name)
        with ZipFile(source) as src, ZipFile(target, "x") as dst:
            for entry in src.infolist():
                raw = src.read(entry)
                if entry.filename == "_rels/.rels" and label != "namespace":
                    old = b"http://purl.oclc.org/ooxml/officeDocument/relationships/extendedProperties"
                    assert raw.count(old) == 1
                    raw = raw.replace(old, b"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties")
                if entry.filename == MOVED and label != "relationship":
                    raw = raw.replace(b"http://purl.oclc.org/ooxml/officeDocument/extendedProperties",
                                      b"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties")
                    raw = raw.replace(b"http://purl.oclc.org/ooxml/officeDocument/docPropsVTypes",
                                      b"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes")
                dst.writestr(entry, raw)
        assert describe(target)["properties"] == describe(source)["properties"]
        yield target


def content(doc, ext):
    if ext == "docx":
        return doc.Text.String.strip()
    if ext == "xlsx":
        return doc.Sheets.getByIndex(0).getCellRangeByName("A1").Value
    page = doc.DrawPages.getByIndex(0)
    return "".join(page.getByIndex(i).String for i in range(page.Count)).strip()


def run(soffice, office, output):
    sys.path.insert(0, str(SCRIPTS))
    verify = runpy.run_path(str(SCRIPTS/"check-writer-revisions-lo.py"))["verify"]
    output.mkdir()
    log = output/"properties.json"
    report = {"result":"running", "cases":{}, "mixed_controls":{}}

    def save():
        log.write_text(json.dumps(report, indent=2, ensure_ascii=False), encoding="utf8")

    def observe(load, option, toolkit, version):
        report["version"] = version
        for ext, export_filter in FILTERS.items():
            for edited in (False, True):
                source = office/("strict-edited."+ext) if edited else FIXTURES/("strict."+ext)
                alternate = output/("moved-"+source.name)
                relocate(source, alternate)
                expected = (11 if edited else 7) if ext == "xlsx" else ("Strict 修改" if edited else "Strict 原文")
                inputs = [source, alternate]
                if not edited:
                    inputs.extend(mixed_controls(source, output))
                for path in inputs:
                    saved = output/("resaved-"+path.name)
                    group = "cases" if path in (source, alternate) else "mixed_controls"
                    item = report[group][path.name] = {"input":describe(path)}
                    save()
                    for stage, file in (("open", path), ("reopen", saved)):
                        item["stage"] = stage
                        save()
                        doc = load(file, read_only=True)
                        try:
                            props = doc.getDocumentProperties().getUserDefinedProperties()
                            item[stage] = dict(value=content(doc, ext), user_properties={
                                p.Name: str(props.getPropertyValue(p.Name))
                                for p in props.getPropertySetInfo().getProperties() if p.Name in FIELDS})
                            assert item[stage]["value"] == expected, (path.name, stage, item)
                            if stage == "open":
                                item["stage"] = "save"
                                save()
                                doc.storeToURL(saved.as_uri(), (option("FilterName", export_filter),))
                        finally:
                            doc.close(True)
                    item["output"] = describe(saved)
                    actual = item["output"]["properties"]
                    item["differences"] = {k: [v, actual.get(k)] for k,v in item["input"]["properties"].items()
                                           if actual.get(k) != v}
                    item["stage"] = "complete"
                    save()

    try:
        verify(soffice, office, "properties", True, observe=observe)
        assert len(report["cases"]) == 12 and len(report["mixed_controls"]) == 9
        report["result"] = ("differences" if any(row["differences"] for row in report["cases"].values())
                            else "passed")
    except BaseException:
        report["result"] = "failed"
        raise
    finally:
        save()
    print("Extended properties after resave:", report["result"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("office", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions required")
    run(args.soffice, args.office.resolve(strict=True), args.output.resolve())
