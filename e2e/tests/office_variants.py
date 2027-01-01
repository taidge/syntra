"""Produce external Office variants and check that LibreOffice reopens each one."""
import hashlib
import json
from pathlib import Path
from typing import NamedTuple
import platform
from xml.etree import ElementTree as ET
from zipfile import ZipFile

# Macro-enabled containers are exported from macro-free inputs. No executable
# VBA is included. Check the main content type before reopening each file.
OPEN_XML = "application/vnd.openxmlformats-officedocument."
TYPES = {
    "dotx": OPEN_XML+"wordprocessingml.template.main+xml",
    "xlsb": "application/vnd.ms-excel.sheet.binary.macroEnabled.main",
    "xltx": OPEN_XML+"spreadsheetml.template.main+xml",
    "potx": OPEN_XML+"presentationml.template.main+xml",
    "ppsx": OPEN_XML+"presentationml.slideshow.main+xml",
    "docm": "application/vnd.ms-word.document.macroEnabled.main+xml",
    "xlsm": "application/vnd.ms-excel.sheet.macroEnabled.main+xml",
    "pptm": "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
}


BINARY = Path(__file__).resolve().parents[2] / "crates/export/tests/fixtures/binary.xlsb"


class EncryptedFixture(NamedTuple):
    sha256: str
    password: str
    reader: str
    values: list


NATIVE = {
    "example_password.docx": EncryptedFixture(
        "0605624697328060fdc75ca9929ea20b9d63ebed9387ff1a97aaf9979757234a",
        "Password1234_", "Office Open XML Text", ["Lorem ipsum", ""]),
    "example_password.xlsx": EncryptedFixture(
        "3f792e3902a615bf0e91771f3f3016b80d59098b8e492efcdc0752748e15b997",
        "Password1234_", "Calc Office Open XML", ["lorem", "ipsum"]),
    "testPPT_protected_passtika.pptx": EncryptedFixture(
        "c06c45e88ab3dcb17ae2c662085be504cad48c836c245367491c448b96c1c02a",
        "tika", "Impress MS PowerPoint 2007 XML",
        ["Encrypted", "This is an encrypted PowerPoint 2007 slide."]),
}


def source_path(folder, source):
    if source in NATIVE:
        return BINARY.parent / "native-encrypted" / source
    return BINARY if source == BINARY.name else folder / source


def sample_name(source, ext):
    return source if source in NATIVE else "sample." + ext


FILTERS = {
    **{name: {Path(name).suffix[1:]: item.reader} for name, item in NATIVE.items()},
    BINARY.name: {"xlsb": "Calc MS Excel 2007 Binary"},
    "sections.docx": {
        "doc": "MS Word 97", "dot": "MS Word 97 Vorlage", "odt": "writer8",
        "docx": "Office Open XML Text", "dotx": "Office Open XML Text Template",
        "docm": "Office Open XML Text VBA",
    },
    "imported-standard.xlsx": {
        "xls": "MS Excel 97", "xlt": "MS Excel 97 Vorlage/Template", "ods": "calc8",
        "xlsx": "Calc Office Open XML", "xltx": "Calc Office Open XML Template",
        "xlsm": "Calc Office Open XML VBA",
    },
    "imported-standard.pptx": {
        "ppt": "MS PowerPoint 97", "pot": "MS PowerPoint 97 Vorlage",
        "pps": "MS PowerPoint 97 AutoPlay", "odp": "impress8",
        "pptx": "Impress Office Open XML", "potx": "Impress Office Open XML Template",
        "ppsx": "Impress Office Open XML AutoPlay", "pptm": "Impress MS PowerPoint 2007 XML VBA",
    },
}
LEGACY = {"doc", "dot", "xls", "xlt", "ppt", "pot", "pps"}
COMPOUND = bytes.fromhex("d0cf11e0a1b11ae1")


def check_type(target, kind, ext):
    main = {"docx":"/word/document.xml","xlsx":"/xl/workbook.xml","pptx":"/ppt/presentation.xml"}[kind]
    if ext == "xlsb":
        main = "/xl/workbook.bin"
    with ZipFile(target) as package:
        assert main[1:] in package.namelist()
        types = ET.fromstring(package.read("[Content_Types].xml"))
        definition, = types.findall(f"{{*}}Override[@PartName='{main}']")
        assert definition.get("ContentType") == TYPES[ext], (ext,definition.attrib)
        assert not any(p.lower().endswith("vbaproject.bin") for p in package.namelist())


def verify_content(doc, kind):
    if kind == "docx":
        assert doc.Text.createEnumeration().nextElement().String == "Alpha"
    elif kind == "xlsx":
        doc.calculateAll()
        assert doc.Sheets.getByName("Data").getCellRangeByName("C1").Value == 35
    else:
        page = doc.DrawPages.getByIndex(0)
        assert any(getattr(shape, "String", None) == "Rich title" for shape in page)


def generate(folder, with_office):
    variants = folder / "variants"
    variants.mkdir(exist_ok=True)
    output = variants / "sources.json"
    (variants / "uploads.json").write_text('{"result":"incomplete"}', encoding="utf-8")
    report = {"os": platform.platform(), "result": "incomplete",
              "generator_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
              "samples": {}}
    def checkpoint(step, file):
        report["pending"] = dict(step=step, file=file.name, source=original.name, source_sha256=source_sha)
        output.write_text(json.dumps(report, indent=2), encoding="utf-8")

    def observe(load, option, toolkit, version):
        assert report.setdefault("version", version) == version
        # MacroExecMode.NEVER_EXECUTE, UpdateDocMode.NO_UPDATE.
        safe = (option("MacroExecutionMode", 0), option("UpdateDocMode", 0), option("AsTemplate", False))
        key = NATIVE[source].password if native else "syntra-fixture"
        exports = [(ext, name, variants / sample_name(source, ext),
                    (option("Password", key),) if ext == kind else ())
                   for ext, name in filters.items()]
        # storeToURL exports a copy, leaving the read-only source open.
        # Close the source before independently reopening any of its outputs.
        if binary or native:
            (_, _, target, _), = exports
            target.write_bytes(original.read_bytes())
        else:
            checkpoint("open", original)
            doc = load(original, read_only=True, extra=safe)
            verify_content(doc, kind)
            for _, name, target, password in exports:
                checkpoint("export", target)
                print("Exporting", target.name, flush=True)
                doc.storeToURL(target.as_uri(), (option("FilterName", name), option("Overwrite", True)) + password)
                toolkit.processEventsToIdle()
            checkpoint("close source", original)
            doc.close(True)
            toolkit.processEventsToIdle()
        for ext, name, target, password in exports:
            checkpoint("inspect", target)
            data = target.read_bytes()
            if ext in TYPES:
                check_type(target,kind,ext)
            elif ext.startswith("od"):
                suffix = {"odt": "text", "ods": "spreadsheet", "odp": "presentation"}[ext]
                with ZipFile(target) as z:
                    assert z.read("mimetype").decode() == "application/vnd.oasis.opendocument." + suffix
            else:
                assert data.startswith(COMPOUND), target
                assert ("EncryptedPackage".encode("utf-16-le") in data) == bool(password)
            checkpoint("reopen", target)
            copy = load(target, read_only=True, extra=safe+password)
            if native:
                if kind == "docx":
                    values = []
                    paragraphs = copy.Text.createEnumeration()
                    while paragraphs.hasMoreElements():
                        values.append(paragraphs.nextElement().String)
                elif kind == "xlsx":
                    row, = copy.Sheets.getByIndex(0).getCellRangeByName("A1:B1").getDataArray()
                    values = list(row)
                else:
                    slide, = copy.DrawPages
                    values = [shape.String for shape in slide]
                assert values == NATIVE[source].values, (source, values)
                generator = copy.DocumentProperties.Generator
            else:
                verify_content(copy, kind)
            if binary:
                row, = copy.Sheets.getByName("Data").getCellRangeByName("A1:C1").getDataArray()
                assert tuple(row) == (12, 23, 35), row
            detected = next(v.Value for v in copy.getArgs() if v.Name == "FilterName")
            if ext in LEGACY or binary or native:
                assert detected == name, (ext, detected, name)
            checkpoint("close copy", target)
            copy.close(True)
            toolkit.processEventsToIdle()
            report["samples"][target.name] = {
                "filter": name, "detected": detected, "source": source, "source_sha256": source_sha,
                "encrypted": bool(password), "main_type": TYPES.get(ext), "sha256": hashlib.sha256(data).hexdigest(),
            }
            if native:
                report["samples"][target.name]["generator"] = generator
            if binary or native:
                report["samples"][target.name]["values"] = values if native else row

    # Keep each original and its copies in a private process. The session
    # owner stops it on failure without issuing more calls on a dead bridge.
    output.write_text(json.dumps(report), encoding="utf-8")
    for source, filters in FILTERS.items():
        binary = source == BINARY.name
        kind = "xlsx" if binary else Path(source).suffix[1:]
        native = source in NATIVE
        original = source_path(folder, source)
        source_sha = hashlib.sha256(original.read_bytes()).hexdigest()
        checkpoint("start", original)
        if native:
            assert source_sha == NATIVE[source].sha256, source
        with_office(observe)
    del report["pending"]
    report["result"] = "passed"
    output.write_text(json.dumps(report, indent=2), encoding="utf-8")
