"""Isolate which tab stop the reader uses after a paragraph cancels a level stop."""
import argparse
from io import BytesIO
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZipFile, ZipInfo

from lxml import etree as ET

from numbering_pages import printed, writer_numbering
from repacked_pages import convert, digest
from schema.verify import check_sdk, sdk
import print_probes
import word_layout

W = writer_numbering.W
# The first two numbers change together, so the inherited position should
# always be cancelled. Only the last number should move item13.
CASES = {"baseline": (1080, 1440, None), "move-level": (1200, 1440, None),
         "move-direct": (1080, 1800, None), "direct-only": (None, 1440, None),
         "grid-36": (1080, 1440, 720), "grid-32": (1080, 1440, 640)}


def set_grid(parts, twips):
    assert "word/settings.xml" not in parts
    settings = ET.Element(W+"settings", nsmap={"w": W[1:-1]})
    ET.SubElement(settings, W+"defaultTabStop", {W+"val": str(twips)})
    parts["word/settings.xml"] = ET.tostring(settings)
    for part, tag, attrs in [
        ("word/_rels/document.xml.rels", "Relationship", dict(
            Id="grid", Target="settings.xml",
            Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings")),
        ("[Content_Types].xml", "Override", dict(
            PartName="/word/settings.xml",
            ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml")),
    ]:
        root = ET.fromstring(parts[part])
        ET.SubElement(root, ET.QName(ET.QName(root).namespace, tag), attrs)
        parts[part] = ET.tostring(root)


def variant(source, level, direct, grid):
    with ZipFile(source) as package:
        parts = {name: package.read(name) for name in package.namelist()}
    writer_numbering.check(parts, {"fixture": source.name})
    numbering = ET.fromstring(parts["word/numbering.xml"])
    document = ET.fromstring(parts["word/document.xml"])
    inherited, = numbering.iter(W+"tab")
    clear, = document.findall(f".//{W}tab[@{W}val='clear']")
    clear, override = clear.getparent()
    assert clear.get(W+"val") == "clear" and override.get(W+"pos") == "1440"
    for tab in (inherited, clear):
        if level is None:
            group = tab.getparent()
            group.remove(tab)
            if not len(group):
                group.getparent().remove(group)
        else:
            tab.set(W+"pos", str(level))
    override.set(W+"pos", str(direct))
    parts["word/document.xml"] = ET.tostring(document, encoding="UTF-8")
    parts["word/numbering.xml"] = ET.tostring(numbering, encoding="UTF-8")
    if grid is not None:
        set_grid(parts, grid)
    return pack(parts)


def pack(parts):
    data = BytesIO()
    with ZipFile(data, "w") as output:
        for name, raw in parts.items():
            entry = ZipInfo(name)
            entry.create_system = 0
            output.writestr(entry, raw)
    return data.getvalue()


def signature(path):
    with ZipFile(path) as package:
        def tabs(name, tag):
            root = ET.fromstring(package.read("word/"+name+".xml"))
            return [[(t.get(W+"pos"), t.get(W+"val")) for t in node.iter(W+"tab")]
                    for node in root.iter(W+tag)]
        settings = "word/settings.xml"
        step = None
        if settings in package.namelist():
            setting = ET.fromstring(package.read(settings)).find(W+"defaultTabStop")
            if setting is not None:
                step = setting.get(W+"val")
        return step, tabs("document", "p"), tabs("numbering", "lvl")


def syntra_result(path, check):
    saved = path.parent/"syntra"/path.name
    assert check["name"] == path.name and check["sha256"] == digest(saved)
    assert not check_sdk(check) and signature(saved) == signature(path), path
    result = dict(sdk=check)
    for phase in ("original", "reopened"):
        pdf = saved.with_name(f"{saved.stem}-{phase}.pdf")
        page = word_layout.inspect(path.name, pdf, "accepted")
        assert not page["differences"], (path.name, phase, page["differences"])
        result[phase] = dict(pdf=digest(pdf), geometry=page["geometry"], top_pt=page["top_pt"])
    for key in ("geometry", "top_pt"):
        assert result["original"][key] == result["reopened"][key], (path, key)
    return result


def observation(folder, checks, version):
    source = folder/"list-accepted.docx"
    manifest = json.loads((folder/"rust-tests.json").read_bytes())
    assert manifest["result"] == "passed" and digest(source) == manifest["outputs"][source.name]["sha256"]
    assert version == json.loads((folder/"numbering-pages.json").read_bytes())["version"]
    report = dict(version=version, source=digest(source), script=digest(Path(__file__)), cases={})
    rows = writer_numbering.contents("accepted")
    base = printed((folder/"numbering-pages/list-accepted.pdf").read_bytes(), rows, "accepted")
    positions = {text: i for i, (_, text) in enumerate(rows)}
    report["syntra"] = print_probes.evidence(folder/"numbering-tabs")
    for name, check, saved in zip(CASES, checks[:len(CASES)], checks[len(CASES):], strict=True):
        path = folder/"numbering-tabs"/(name+".docx")
        assert path.read_bytes() == variant(source, *CASES[name])
        assert check["name"] == path.name and check["sha256"] == digest(path)
        assert not check_sdk(check)
        pdf = path.with_suffix(".pdf")
        page = printed(pdf.read_bytes(), rows, name)
        if name == "baseline":
            assert page == base
        assert page["labels"] == base["labels"] and page["top_pt"] == base["top_pt"]
        _, direct, grid = CASES[name]
        # Both grid cases cross the first default stop (32 or 36pt).
        # The label begins 15pt from the margin and ends before the second.
        text, expected = ("item16", 2*(grid/20) - 15) if grid else ("item13", direct/20 - 18)
        grid_advance = page["geometry"][positions["item16"]]["advance"]
        actual = page["geometry"][positions[text]]["advance"]
        report["cases"][name] = dict(text=text, expected_pt=expected, actual_pt=actual,
                                     item16_pt=grid_advance, syntra=syntra_result(path, saved),
                                     sdk=check, pdf_sha256=digest(pdf), matched=abs(expected-actual)<0.6)
    report["result"] = "matched" if all(r["matched"] for r in report["cases"].values()) else "differences"
    return report


def evidence(folder, report):
    checks = [report["cases"][name]["sdk"] for name in CASES]
    checks += [report["cases"][name]["syntra"]["sdk"] for name in CASES]
    assert report == observation(folder, checks, report["version"])
    return report


def probe(folder, soffice, dotnet):
    dest = folder/"numbering-tabs"
    dest.mkdir()
    paths = [dest/(name+".docx") for name in CASES]
    for path in paths:
        path.write_bytes(variant(folder/"list-accepted.docx", *CASES[path.stem]))
    print_probes.print_probes(dest, paths)
    version = subprocess.check_output([soffice, "--version"], timeout=30).decode().strip()
    with TemporaryDirectory(dir=folder.parent) as tmp:
        checks = sdk(dotnet, Path(tmp), paths + [dest/"syntra"/p.name for p in paths])
        convert(soffice, Path(tmp), dest, paths)
    report = observation(folder, checks, version)
    (dest/"report.json").write_text(json.dumps(report, indent=2), encoding="utf8")
    for name, result in report["cases"].items():
        print(name, result["text"], result["expected_pt"], result["actual_pt"], result["item16_pt"])


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Tab comparison requires assertions")
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path)
    parser.add_argument("--soffice", default="soffice")
    parser.add_argument("--dotnet", default="dotnet")
    args = parser.parse_args()
    probe(args.folder.resolve(strict=True), args.soffice, args.dotnet)
