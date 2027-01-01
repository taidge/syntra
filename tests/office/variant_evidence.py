"""Cross-check variant readers, immutable downloads and renamed upload diagnostics."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import external_requests

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT/"e2e/tests"))
from office_variants import COMPOUND, FILTERS, LEGACY, NATIVE, TYPES, check_type, sample_name, source_path


def sha(data):
    return hashlib.sha256(data).hexdigest()


def load(path):
    return json.loads(path.read_bytes())


def _check(office, sources, uploads):
    folder = office/"variants"
    assert sources["generator_sha256"] == sha((ROOT/"e2e/tests/office_variants.py").read_bytes())
    assert "pending" not in sources
    assert sources["result"] == uploads["result"] == "passed"
    expected = {sample_name(source, ext): (source, driver) for source, formats in FILTERS.items()
                for ext, driver in formats.items()}
    assert sources["samples"].keys() == uploads["samples"].keys() == expected.keys()
    generators = {"docx": "Microsoft Office Word", "xlsx": "Microsoft Macintosh Excel",
                  "pptx": "Microsoft Office PowerPoint"}
    for name, sample in sources["samples"].items():
        row = uploads["samples"][name]
        data = (folder/name).read_bytes()
        assert row["sha256"] == sample["sha256"] == sha(data)
        ext = name.split(".")[1]
        assert (sample["source"], sample["filter"]) == expected[name]
        source = source_path(office, sample["source"])
        assert sample["source_sha256"] == sha(source.read_bytes())
        assert sample["encrypted"] == (ext in ("docx","xlsx","pptx"))
        assert row["diagnostic"]["category"] == "unsupported"
        assert row["diagnostic"]["location"] == ("container" if sample["encrypted"] else "format")
        assert sample["main_type"] == TYPES.get(ext)
        if sample["encrypted"]:
            assert data.startswith(COMPOUND) and "EncryptedPackage".encode("utf-16-le") in data
            assert row["diagnostic"]["part"] == "/"
            if name in NATIVE:
                assert sample["generator"] == generators[ext]
                assert sample["sha256"] == sample["source_sha256"] == NATIVE[name].sha256
                assert sample["values"] == NATIVE[name].values and sample["detected"] == sample["filter"]
                assert row.get("renamed", {}).get("category") == "unsupported"
                assert row["renamed"]["part"] == "/" and row["renamed"]["location"] == "container"
        elif ext in TYPES:
            if ext == "xlsb":
                assert sample["values"] == [12, 23, 35]
                assert sample["sha256"] == sample["source_sha256"]
                assert sample["detected"] == sample["filter"]
                assert row.get("renamed", {}).get("location") == "/xl/workbook.bin"
            check_type(folder/name, "xlsx" if ext == "xlsb" else source.suffix[1:], ext)
            assert row.get("renamed",{}).get("part") == "[Content_Types].xml"
            assert row["renamed"]["category"] == "unsupported"
        elif ext in LEGACY:
            assert sample["detected"] == sample["filter"]
            assert data.startswith(COMPOUND) and "EncryptedPackage".encode("utf-16-le") not in data
            assert row.get("renamed", {}).get("category") == "unsupported"
            assert row["renamed"]["part"] == "/" and row["renamed"]["location"] == "container"
    native = {name: sources["samples"][name]["generator"] for name in NATIVE}
    return dict(version=sources["version"], samples=len(expected), native_encrypted=native,
                renamed=len(TYPES)+len(LEGACY)+len(NATIVE),
                uploads_sha256=sha((folder/"uploads.json").read_bytes()))


# Public Apache POI SimpleMacro inputs. The hash pins the entire reviewed
# package, including the compiled project, VBA source and relationships.
VBA = {
    "docm": ("fd591958fcf5322f72c0a740e9606309c949254bda4c3d9bd966481ddf220563",
             "word/document.xml", {"dotm": "word.template.macroEnabledTemplate"}),
    "xlsm": ("f76c986f4ebc25c2cc57c088b2511a1269f4bd61d6223a2ab58db351da348ba6",
             "xl/workbook.xml", {"xltm": "excel.template.macroEnabled"}),
    "pptm": ("8a3573c82fd07a301d7f175b8bee646c0b58eb8a945bd0ff408225b6e2b89b15",
             "ppt/presentation.xml", {"potm": "powerpoint.template.macroEnabled",
                                      "ppsm": "powerpoint.slideshow.macroEnabled"}),
}


def _vba_parts(parts, main, main_type, project, digest):
    root, filename = main.split("/")
    rels = ET.fromstring(parts[f"{root}/_rels/{filename}.rels"])
    relation, = [r for r in rels if r.get("Type") ==
                 "http://schemas.microsoft.com/office/2006/relationships/vbaProject"]
    assert relation.get("Target") == "vbaProject.bin" and relation.get("TargetMode", "Internal") == "Internal"
    types = ET.fromstring(parts["[Content_Types].xml"])
    definition, = types.findall(f"{{*}}Override[@PartName='/{main}']")
    assert definition.get("ContentType") == main_type
    binary, = types.findall("{*}Default[@Extension='bin']")
    assert binary.get("ContentType") == "application/vnd.ms-office.vbaProject"
    payload = parts.get(project, b"")
    assert payload.startswith(COMPOUND) and sha(payload) == digest


def _vba_diagnostics(row, ext, project, index):
    for key, part, location in [("original", ext, "format"), ("renamed", project, f"ZIP entry {index}")]:
        reason = row.get(key, {})
        assert reason.get("category") == "unsupported"
        assert (reason["part"], reason["location"]) == (part, location)


def vba_evidence(folder, rows):
    projects, controls, expected = {}, [], set()

    def reject(case, check, *args):
        try:
            check(*args)
        except AssertionError:
            controls.append(case)
            return
        raise AssertionError(f"Accepted invalid VBA evidence: {case}")

    for source, (digest, main, variants) in VBA.items():
        original = ROOT/"crates/export/tests/fixtures/vba"/f"SimpleMacro.{source}.bin"
        assert sha(original.read_bytes()) == digest
        project = main.split("/")[0] + "/vbaProject.bin"
        with ZipFile(original) as package:
            parts = {name: package.read(name) for name in package.namelist()}
        projects[source] = sha(parts[project])
        for ext in (source, *variants):
            name = "SimpleMacro." + ext
            expected.add(name)
            row = rows.get(name, {})
            path = folder/(name + ".bin")
            assert row.get("sha256") == sha(path.read_bytes())
            main_type = TYPES[source]
            if ext == source:
                assert row["sha256"] == digest
            else:
                main_type = "application/vnd.ms-" + variants[ext] + ".main+xml"
            with ZipFile(path) as package:
                names = package.namelist()
                assert len(names) == len(parts) and set(names) == parts.keys()
                actual = {key: package.read(key) for key in names}
            args = main, main_type, project, projects[source]
            _vba_parts(actual, *args)
            manifest = parts["[Content_Types].xml"].replace(TYPES[source].encode(), main_type.encode())
            assert actual == {**parts, "[Content_Types].xml": manifest}
            index = names.index(project)
            _vba_diagnostics(row, ext, project, index)
            altered = deepcopy(row)
            altered["renamed"]["location"] = "format"
            reject(ext + "/location", _vba_diagnostics, altered, ext, project, index)
            missing = actual.copy()
            data = missing.pop(project)
            reject(ext + "/missing", _vba_parts, missing, *args)
            reject(ext + "/truncated", _vba_parts, {**missing, project: data[:-1]}, *args)
    assert rows.keys() == expected
    return dict(projects=projects, files=sorted(expected), uploads=2 * len(expected), controls=controls)


def verify(office):
    events = [json.loads(line) for line in (office/"uno-variants.jsonl").read_bytes().splitlines()]
    # Both callers already validate every start, shutdown and process exit.
    launches = sum(e["stage"] == "connected" for e in events)
    assert launches == len(FILTERS)
    uploads = load(office/"variants/uploads.json")
    raw = (office/"variants/sources.json").read_bytes()
    assert uploads["sources_sha256"] == sha(raw)
    sources = json.loads(raw)
    verified = _check(office, sources, uploads)
    controls = []
    for name in ("sample.ppsx", "sample.pps", "sample.xlsb", *NATIVE):
        stale_upload = deepcopy(uploads)
        del stale_upload["samples"][name]["renamed"]
        try:
            _check(office, sources, stale_upload)
        except AssertionError:
            controls.append(name)
        else:
            raise AssertionError(f"Accepted missing {name} rename check")
    mismatches = []
    for name in NATIVE:
        for field, bad in (("generator", "LibreOffice"), ("values", [])):
            altered = deepcopy(sources)
            altered["samples"][name][field] = bad
            try:
                _check(office, altered, uploads)
            except AssertionError:
                mismatches.append(f"{name}/{field}")
            else:
                raise AssertionError(f"Accepted wrong {field} for {name}")
    vba = vba_evidence(office/"variants", uploads["vba"])
    requests = external_requests.verify(office/"variants", uploads)
    return dict(verified, vba=vba, external_requests=requests, launches=launches, missing_rename_controls=controls,
                native_reader_controls=mismatches)
