"""Check the actual whole-workbook PDF exported by LibreOffice Calc."""
import argparse
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from xml.etree import ElementTree as ET
import re
import sys

import pymupdf
import formula_cases
import dynamic_cases
import note_cases
import thread_cases
from zipfile import ZipFile
import series_cases
import pivot_cases
sys.path.insert(0,str(Path(__file__).resolve().parents[3]/"e2e/tests"))
import series_probe
import worksheet_values
import series_scope
from office_comparison import Comparison, comparison_report


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def drawing_boxes(doc):
    # PDF image inventories include the parts outside a clip path. Measure
    # the actual painted pixels in points at 72 dpi instead.
    markers = {bytes.fromhex(rgb): rgb for rgb in ("00c000", "ff8000", "ff0000", "0000ff", "ff00ff", "00cccc")}
    source = Comparison(file=Path(doc.name).name, stage="pixels")
    source.expect("pages", len(doc), 2)
    result = []
    for page, names in zip(doc, ({"00c000", "ff0000", "0000ff", "ff00ff"}, {"00c000", "00cccc"})):
        pix = page.get_pixmap(colorspace=pymupdf.csRGB, alpha=False)
        data = pix.samples
        boxes = {}
        for pos in range(0, len(data), 3):
            name = markers.get(data[pos:pos+3])
            if name is None:
                continue
            y, x = divmod(pos // 3, pix.width)
            box = boxes.setdefault(name, [x, y, x, y, 0])
            box[0] = min(x, box[0])
            box[2] = max(x, box[2])
            box[3] = y
            box[4] += 1
        check = source.at(page=page.number+1)
        check.expect("marker colors", sorted(boxes), sorted(names))
        for name, (left, top, right, bottom, count) in boxes.items():
            width, height = right - left + 1, bottom - top + 1
            marker = check.at(rgb=name, bounds=[left, top, right, bottom])
            if count != width * height:
                for y in range(top, bottom + 1):
                    for x in range(left, right + 1):
                        pos = 3 * (y * pix.width + x)
                        marker.at(x=x, y=y).expect("pixel", data[pos:pos+3].hex(), name)
            # Red and blue enter and leave the first area. Cyan leaves
            # the second. All three must be narrower than the original.
            if name in {"ff0000", "0000ff", "00cccc"}:
                maximum = 40 if name == "00cccc" else 45
                if not 6 < width < maximum:
                    marker.expect("width", width, {"min":7, "max":maximum-1})
        result.append(boxes)
    return result


def drawing_pages(doc, pages):
    boxes = drawing_boxes(doc)
    for page, labels in enumerate((("FIRST", "START", "END"), ("SECOND", "LAST", "Regional", "sales")), 1):
        check = Comparison(file=Path(doc.name).name, stage="text", page=page)
        for label in (*labels, "OMITTED", *(("Regional",) if page == 1 else ())):
            check.at(label=label).expect("present", label in pages[page-1], label in labels)
    return boxes


def check_colors(item):
    mode = item["mode"]
    # The two sheets exercise independent fill and font criteria. Only the
    # first sheet in the replaced file should gain B4 after turning it red.
    expected = {
        "rich-colors": [([2, 4, 7], [2, 7])],
        "rich-roundtrip": [([2, 4, 7], [2, 7])],
        "colored": [([2, 4, 5], [2, 5]), ([3, 4, 7], [3, 7])],
        "colored-edited": [([4, 5, 6], [5, 6]), ([2, 3, 4, 7], [2, 3, 7])],
        "colored-replaced": [([2, 7], [2, 4, 7]), ([2, 4, 5], [2, 5])],
        "colored-defaults": [([8], []), ([5, 6, 8], [5, 6])],
    }[mode]
    deviations = {
        # Calc checks the base font, even for cells whose runs override it.
        ("rich-colors", 0): ([5, 6], [5, 6]),
        ("rich-roundtrip", 0): ([5, 6], [5, 6]),
        ("colored", 0): ([], []),
        ("colored", 1): ([2, 5, 6, 8], [2, 5, 6, 8]),
    }
    assert item.get("execution") == "database.refresh" and len(item.get("colors", [])) == len(expected), mode
    results = {}
    for i, (steps, (opened, changed)) in enumerate(zip(item["colors"], expected)):
        assert steps["opened"] == opened and steps["cleared"] == list(range(2, 9)), steps
        observed = steps["reapplied"], steps["changed_color"]
        assert observed == (opened, changed) or observed == deviations.get((mode, i)), (mode, i, steps)
        results[mode + ("-Font" if i or mode.startswith("rich-") else "-Fill")] = {
            **steps, "reapplied_correctly": observed[0] == opened, "changed_correctly": observed[1] == changed,
        }
    return results


def reject_changed_copies(folder):
    """Mutate a real saved part and require the specific cell failure, independent of its hash."""
    part = "xl/worksheets/sheet1.xml"
    rejected = []
    with TemporaryDirectory(dir=folder) as scratch:
        for mode, address, field in (
            ("dates-1904", "B5", "serial"),
            ("dates-1900", "B5", "formula"),
            ("dates-1900", "A5", "changed format"),
            ("values", "C1", "text"),
        ):
            copy = Path(scratch) / (mode + ".xlsx")
            with ZipFile(folder / "calc-readback" / copy.name) as source, ZipFile(copy, "w") as target:
                sheet = ET.fromstring(source.read(part))
                cells = {c.get("r"): c for c in sheet.iterfind(".//{*}c")}
                cell = cells[address]
                if field == "changed format":
                    cell.set("s", cells["A6"].get("s", "0"))
                elif field == "formula":
                    cell.find("{*}f").text = "A4+1"
                elif field == "serial":
                    cell.find("{*}v").text = "62"
                else:
                    cell.clear()
                    cell.attrib.update(r=address, t="inlineStr")
                    ns = cell.tag.removesuffix("c")
                    ET.SubElement(ET.SubElement(cell, ns+"is"), ns+"t").text = "123"
                for name in source.namelist():
                    target.writestr(name, ET.tostring(sheet) if name == part else source.read(name))
            try:
                worksheet_values.inspect_copy(copy, mode)
            except AssertionError as exc:
                failure = exc.args[0]
                assert failure["field"] == field and failure["cell"] == address, failure
                rejected.append(dict(mode=mode, cell=address, field=field))
            else:
                raise AssertionError((mode, address, field))
    return rejected


def value_differences(checks):
    differences = {}
    for item in checks:
        mode = item["mode"]
        if mode.startswith("values"):
            losses = [stage for stage, lost in (
                ("open", item["types"][1] == "EMPTY"),
                ("save", item["empty_string_after_save"] == "blank"),
                ("reopen", item["reopened_types"][1] == "EMPTY"),
            ) if lost]
            if losses:
                differences[mode] = losses
        elif mode == "dates-1900" and item["display_differences"]:
            differences[mode] = item["display_differences"]
    return differences


def check_value_readback(folder, item):
    mode = item["mode"]
    saved = folder / "calc-readback" / item["fixture"]
    actual = worksheet_values.inspect_copy(saved, mode)
    assert item["saved_sha256"] == actual["sha256"], mode
    if mode.startswith("values"):
        assert item["empty_string_after_save"] == actual["empty_string_after_save"], mode
        assert item["reopened_text"] == item["formatted"][:3] == ["", "", "00123"], mode
        assert item["reopened_types"] == item["types"][:3], mode
        assert item["reopened_types"] in (["EMPTY", "EMPTY", "TEXT"], ["EMPTY", "TEXT", "TEXT"]), mode
        return
    day = "1904-03-31" if mode == "dates-1904" else "1900-03-30"
    assert item["edited_display"] == day + " 12:00" and item["edited"] == 91.5, mode
    for phase, expected in (("values", [(x, x + 1) for x in worksheet_values.SERIALS]),
                            ("reopened", worksheet_values.edited_rows())):
        assert len(item[phase]) == len(expected), mode
        for row, pair in zip(item[phase], expected):
            assert len(row) == 2 and all(type(x) in (int, float) and abs(x-y) < 1e-10
                                         for x, y in zip(row, pair)), (mode, phase, row)
    if mode == "dates-1900":
        assert item["display_differences"] == [
            dict(serial=n, excel=excel, calc=item["formatted"][i][:10])
            for i, (n, excel) in enumerate(((1, "1900-01-01"), (59, "1900-02-28"), (60, "1900-02-29")), 1)
            if not item["formatted"][i].startswith(excel)
        ], mode


def link_readers(folder, standard, calc):
    """Reject stale, partial or mixed reports before inspecting PDF pixels/text."""
    root = Path(__file__).resolve().parents[3]
    assert standard["result"] == calc["result"] == "passed"
    assert standard["script_sha256"] == digest(Path(__file__).with_name("verify_office_readers.py"))
    assert calc["script_sha256"] == digest(root / "e2e/tests/check-writer-revisions-lo.py")
    assert calc["observation_sha256"] == digest(root / "e2e/tests/office_observation.py")
    assert calc["values_sha256"] == digest(Path(worksheet_values.__file__))
    manifest = root / "tests/office/capabilities.json"
    assert standard["manifest_sha256"] == digest(manifest)
    assert standard["formulas_sha256"] == digest(formula_cases.catalog)
    assert standard["spill_validator_sha256"] == digest(Path(dynamic_cases.__file__))
    assert standard["pivot_validator_sha256"] == digest(Path(pivot_cases.__file__))
    assert standard["threads_validator_sha256"] == digest(Path(thread_cases.__file__))
    assert standard["notes_validator_sha256"] == digest(Path(note_cases.__file__))
    assert standard["series_validator_sha256"] == digest(Path(series_cases.__file__))
    assert standard["formula_validator_sha256"] == digest(Path(formula_cases.__file__))
    assert calc["available_fonts"] and calc["version"]
    series_probe.verify(folder,calc)
    assert calc["reader_report_sha256"] == digest(folder / "evidence.json"), "Reader report changed after Calc started"
    cases = json.loads(manifest.read_text(encoding="utf-8"))
    entries = {entry["id"]: entry for entry in standard["cases"]}
    assert len(entries) == len(standard["cases"]), "duplicate capability evidence"
    assert set(entries) == {case["id"] for case in cases} | {"openpyxl", "python-pptx"}
    assert all(entry["result"] == "passed" for entry in entries.values())
    linked = {}
    for case in cases:
        entry = entries[case["id"]]
        assert entry["result"] == "passed" and entry["expected_corruption_detected"], case["id"]
        for key, hash_key in [("fixture", "sha256"), ("source", "source_sha256")]:
            name = case[key]
            assert entry[key] == name
            if name == "generated" or not name.endswith((".xlsx", ".csv")):
                continue
            # Only a source can refer to a checked-in input. Its edited workbook
            # can share the same prefix and must always come from this run.
            original = Path(__file__).parent / "fixtures" / name
            path = original if key == "source" and original.is_file() else folder / name
            assert digest(path) == entry[hash_key], (case["id"], name)
            linked.setdefault(name, []).append(case["id"])

    csv_modes = {"infer", "text", "auto-plain", "auto-bom"}
    required = csv_modes | {
        "sparse-structure", "notes-edited", *thread_cases.MODES,
        "values", "values-roundtrip", "layout-swapped", "layout-edited", "layout-axis",
        "layout-undo", "layout-redo", "layout-peer-undo", "layout-peer-redo",
        "fixed-undo", "fixed-redo", "sorted-undo", "sorted-redo", "split-row-undo",
        "split-row-redo", "split-col-undo", "split-col-redo", "rules", "rules-roundtrip",
        "print", "print-edited", "print-default", "print-default-edited", "print-large-edited", "scopes", "scopes-edited", "visibility", "visibility-edited", "filtered", "filtered-edited", "filtered-cleared", "ranked", "ranked-edited", "ranked-low", "ranked-bottom", "drawing-areas", "drawing-areas-edited", "spill", "spill-grown", "spill-shrunk", "spill-blocked", "spill-restored", "report-pivots", "report-pivots-edited", "linked-series", "linked-series-edited", "named-series", "named-series-last", "named-series-edited", "dynamic-series", "dynamic-series-edited", "index-series", "index-series-edited", "colored", "colored-edited", "colored-replaced", "colored-defaults", "rich-colors", "rich-roundtrip", "formula-errors", "formula-errors-saved", "arrays", "arrays-saved", "arrays-edited", *[f"functions-{epoch}{stage}" for epoch in (1900, 1904) for stage in ("", "-recalculated", "-edited")], *[f"grouped-{system}{stage}" for system in (1900, 1904) for stage in ("", "-edited", "-regrouped")], "dates-1900", "dates-1904",
    }
    by_mode = {}
    formula_diffs = {}
    for item in calc["checks"]:
        mode = item["mode"]
        assert mode in required and mode not in by_mode, mode
        assert item["result"] == "passed" and item["elapsed_ms"] >= 0, mode
        name = "fields.csv" if mode in csv_modes else mode + ".xlsx"
        assert item["fixture"] == name, mode
        data = (folder / name).read_bytes()
        if mode in {"auto-plain", "auto-bom"}:
            data = data.removeprefix(b"\xef\xbb\xbf")
            if mode == "auto-bom":
                data = b"\xef\xbb\xbf" + data
        assert hashlib.sha256(data).hexdigest() == item["sha256"], (mode, "LibreOffice input")
        if mode.startswith(("dates-", "values")):
            check_value_readback(folder, item)
        if mode.startswith("functions-"):
            for phase, diffs in formula_cases.check_calc(item).items():
                edited = mode.endswith("-edited") != (phase == "changed")
                assert formula_diffs.setdefault(edited, diffs) == diffs, (mode, phase, diffs)
        if mode.startswith("spill"):
            dynamic_cases.check_calc(item, calc["version"])
        if mode.startswith("report-pivots"):
            pivot_cases.check_calc(item)
        if mode.startswith(("linked-series","named-series","dynamic-series","index-series")):
            series_cases.check_calc(item)
            if mode.startswith(("dynamic-series","index-series")):
                Comparison(file=mode+".xlsx", sheet="Report", chart=1, stage="changed").expect(
                    "internal provider", item["internal_provider"], item["chart"] == item["changed_chart"])
        if mode in ("sparse-structure", "notes-edited"):
            assert digest(folder/(mode+"-lo.xlsx")) == item["saved_sha256"]
            note_cases.check_calc(item)
        if mode.startswith("drawing-areas"):
            shift = int(mode.endswith("-edited"))
            assert item.get("drawings") == 7, mode
            chart = Comparison(file=mode+".xlsx", sha256=item["sha256"], chart=1)
            chart.at(stage="opened").chart(item["chart"],
                dict(series=["Sales"], categories=["East","West","East"], values=[[10],[20],[5]]))
            chart.at(stage="changed").chart(item["changed_chart"],
                dict(series=["Sales"], categories=["East","South","East"], values=[[10],[-7.5],[5]]))
            assert item.get("areas") == [[2, 3, 4, 34], [6+shift, 39+shift, 8+shift, 42+shift]], mode
        if mode.startswith(("colored", "rich-")):
            check_colors(item)
            if mode.startswith("colored-"):
                assert item.get("resaved_sha256") == digest(folder / (mode + "-lo.xlsx")), mode
        if mode.startswith(("ranked", "grouped-", "filtered")) and mode != "filtered-cleared":
            assert item.get("execution") == "database.refresh", mode
        if mode.startswith("grouped-"):
            epoch = "1904" in mode
            assert item.get("first_february") == (43861 if epoch else 45323), mode
            regrouped = mode.endswith("-regrouped")
            opened = [3, 6, 7] if regrouped else [2, 3, 6, 8, 9] if mode.endswith("-edited") else [3, 4, 6, 8, 9]
            assert item.get("opened") == opened, mode
            # Allow only observed Calc deviations for comparison. Strict mode
            # below still requires exact rows, including after editing B3.
            known = ([3, 10] if regrouped else [3, 8, 9, 10]) if epoch else [*opened, 10]
            observed = item.get("reapplied")
            assert observed in (opened, known), (mode, observed)
            assert item.get("changed_date") == [r for r in observed if r != 3], mode
            assert item.get("cleared") == list(range(2, 12)), mode
        if mode.startswith("ranked"):
            opened, changed = {
                "ranked": ([4, 5, 6], [3, 5]),
                "ranked-edited": ([3, 5], [4, 5, 6]),
                "ranked-low": ([8, 9, 10], [3, 8]),
                "ranked-bottom": ([8, 9, 10], [3, 8]),
            }[mode]
            assert item.get("opened") == item.get("reapplied") == opened, mode
            observed = item.get("changed_score")
            assert item.get("changed_correctly") == (observed == changed), mode
            if mode in {"ranked-low", "ranked-bottom"}:
                # Only tolerate the measured extra tie at the next score, and only
                # if the independent original and the edited file agree.
                assert observed in (changed, [3, 8, 9, 10]), mode
            else:
                assert observed == changed, mode
            assert item.get("cleared") == list(range(3, 11)), mode
            assert (item.get("operator"), item.get("amount")) == (
                ("BOTTOM_PERCENT", 25) if mode in {"ranked-low", "ranked-bottom"} else ("TOP_VALUES", 2)
            ), mode
        if mode.startswith("filtered"):
            expected = {"filtered": [4, 5, 6, 9, 11], "filtered-edited": [5, 6, 7, 10, 12],
                        "filtered-cleared": [7, 12]}
            assert item.get("hidden_rows") == expected[mode] and item.get("sum") == 133, mode
        if mode in {"visibility", "visibility-edited"}:
            expected_tabs = ["Overview", "Notes"] if mode == "visibility" else ["Notes", "Overview"]
            assert item.get("tabs") == expected_tabs and (item.get("before"), item.get("after")) == (18, 28), mode
        if mode.startswith("arrays"):
            assert {area: expr.replace(";", ",") for area, expr in item["areas"].items()} == {
                "C2:D4": "{=A2:B4*2}", "E2:E4": "{=A2:A4*B2:B4}", "F2": "{=SUM(A2:A4*B2:B4)}",
                "G2:G4": "{=IF(A2:A4>2,B2:B4,0)}", "H2:H4": "{=B2:B4/(A2:A4-3)}",
            }, mode
            assert digest(folder / (mode+"-lo.xlsx")) == item["resaved_sha256"]
            for phase in ("before", "after", "members"):
                edited = (mode == "arrays-edited") != (phase != "before")
                expected = formula_cases.array_values(edited, "err:532")
                if phase == "members":
                    expected[0][3] = 118 if edited else 94
                    expected[1] = [6, 20, 30, 202 if edited else 172, 10, "err:532"]
                assert item[phase] == expected, (mode, phase, item[phase])
        if mode in {"formula-errors", "formula-errors-saved"}:
            assert item["before"] == ["err:522", "err:525", 17, "err:522", 6, "err:522"], mode
            assert item["after"] == [9, 4, 4, 18, 6, 8], mode
        if mode in {"scopes", "scopes-edited"}:
            assert item.get("before") == [5, 18, 72, 8], mode
            assert item.get("after") == [5, 28, 72, 18], mode
        by_mode[mode] = sorted(set(linked[name]))
    assert required == by_mode.keys(), required - by_mode.keys()
    rich = [item["colors"] for item in calc["checks"] if item["mode"].startswith("rich-")]
    assert len(rich) == 2 and rich[0] == rich[1], rich
    actual = {item["mode"]: item["changed_score"] for item in calc["checks"] if item["mode"].startswith("ranked")}
    assert actual["ranked-low"] == actual["ranked-bottom"], actual
    return by_mode


def check_legacy_threads(parts, preview):
    from openpyxl.utils import get_column_letter

    # Do not confuse a partly damaged thread package with a pure legacy
    # resave. Reject orphan parts, dangling relationships and stale types.
    assert not any(p.lower().startswith(("xl/persons/", "xl/threadedcomments/")) for p in parts)
    for name, data in parts.items():
        if name.endswith(".rels"):
            assert not any(link.get("Type") in (thread_cases.REL+"person", thread_cases.REL+"threadedComment")
                           for link in ET.fromstring(data))
    for entry in ET.fromstring(parts["[Content_Types].xml"]):
        assert not entry.get("ContentType", "").lower().endswith((".person+xml", ".threadedcomments+xml"))
        assert not entry.get("PartName", "").lower().startswith(("/xl/persons/", "/xl/threadedcomments/"))
    for index, sheet in enumerate(("Sparse", "Unchanged"), 1):
        root = thread_cases.related(parts, f"xl/worksheets/sheet{index}.xml", "comments")
        authors = [a.text for a in root.find("{*}authors")]
        rows = []
        for node in root.find("{*}commentList"):
            author = int(node.attrib["authorId"])
            assert 0 <= author < len(authors) and "guid" not in node.attrib
            rows.append((node.get("ref"), authors[author],
                         "".join(t.text or "" for t in node.findall(".//{*}t"))))
        assert rows == [(get_column_letter(c+1)+str(r+1), user, text) for r,c,user,text in preview[sheet]], sheet


def check_threads(folder, item, version):
    mode = item["mode"]
    original = mode == "threads"
    shift = int(not original)
    body = "Legacy preview" if original else "\n\n".join(thread_cases.TEXT[key] for key in (10,11,12))
    preview = {
        "Sparse": [[shift, 0, "Lin & Co.", "Remove with origin"], [1+shift, 1, "Lee", body],
                   [59+shift, 26, "Lin & Co.", "Keep <0007> & text"]],
        "Unchanged": [[59, 26, "Lee", "Legacy preview" if original else "Other tab"]],
    }
    legacy = version == "26.2.7.3" and item["notes"] != preview
    if legacy:
        preview["Sparse"][1][2] = "tc=" + thread_cases.guid(10)
        preview["Unchanged"][0][2] = "tc=" + thread_cases.guid(20)
    assert item["notes"] == item["reopened_notes"] == preview, mode
    assert digest(folder/(mode+".xlsx")) == item["sha256"]
    path = folder/(mode+"-lo.xlsx")
    assert digest(path) == item["saved_sha256"]
    with ZipFile(path) as archive:
        parts = {n:archive.read(n) for n in archive.namelist()}
    if legacy:
        check_legacy_threads(parts, preview)
        missing = ["threadedComments", "persons", "displayName"]
    else:
        missing = thread_cases.check(parts, mode, consumer=True)
    return dict(result="differences" if missing else "passed", missing=missing,
                saved_sha256=item["saved_sha256"], reopened=preview)


def formula_mismatches(report):
    """Keep addresses scoped by workbook, including dynamic array edits."""
    return {mode: sorted(cells)
            for family in ("formula_differences", "spills")
            for mode, phases in report[family].items()
            if (cells := {cell for changes in phases.values() for cell in changes})}


def verify(folder, report):
    standard = json.loads((folder / "evidence.json").read_text(encoding="utf-8"))
    evidence = json.loads((folder / "calc-evidence.json").read_text(encoding="utf-8"))
    report["capabilities_by_mode"] = link_readers(folder, standard, evidence)
    # Alter only one field of a known-good report per control.
    checks = evidence["checks"]
    report["changed_copies_rejected"] = reject_changed_copies(folder)
    report["value_differences"] = value_differences(checks)
    report["threads"] = {item["mode"]:check_threads(folder, item, evidence["version"]) for item in checks
                         if item["mode"] in thread_cases.MODES}
    report["spills"] = {item["mode"]:dynamic_cases.check_calc(item, evidence["version"]) for item in checks
                        if item["mode"].startswith("spill")}
    report["dynamic_chart"] = {item["mode"]:series_cases.check_calc(item) for item in checks
                               if item["mode"].startswith(("dynamic-series","index-series"))}
    report["name_probes"] = series_probe.verify(folder,evidence)
    # Exercise Syntra on the identical chart inputs used by the Calc experiment.
    scopes = folder / "scope-fixtures"
    scopes.mkdir(exist_ok=True)
    report["scope_fixtures"] = {}
    for key, payload in series_scope.cases(folder/"named-series.xlsx"):
        fixture = scopes / (key.replace("/", "-") + ".xlsx")
        fixture.write_bytes(payload)
        report["scope_fixtures"][key] = digest(fixture)
    report["named_chart"] = {item["mode"]:series_cases.check_calc(item) for item in checks
                             if item["mode"].startswith("named-series")}
    formula_items = [item for item in checks if item["mode"].startswith("functions-")]
    report["formula_differences"] = {item["mode"]: formula_cases.check_calc(item) for item in formula_items}
    report["formula_execution_result"] = "differences" if formula_mismatches(report) else "passed"
    baseline = evidence["name_probes"]["baseline"]
    union = evidence["name_probes"]["union_values"]
    controls = {
        **{f"wrong_series_binding_{phase}": {"name_probes": {**evidence["name_probes"],
            "baseline": {**baseline, phase: {**baseline[phase],
                "ranges": [baseline[phase]["ranges"][1]] * 2}}}}
           for phase in ("opened", "before", "after")},
        "wrong_local_reference": {"name_probes": {**evidence["name_probes"],
            "unshadowed": {**evidence["name_probes"]["unshadowed"],
                           "chart_sha256": evidence["name_probes"]["baseline"]["chart_sha256"]}}},
        "duplicated_local_values": {"name_probes": {**evidence["name_probes"],
            "unshadowed": {**evidence["name_probes"]["unshadowed"],
                           "after": {**evidence["name_probes"]["unshadowed"]["after"],
                                     "values":[[1,1],[-4.5,-4.5],[3,3]]}}}},
        "missing_both_union_series": {"name_probes": {**evidence["name_probes"],
            "union_values": {**union, **{phase: {**union[phase], "values":[[],[],[]]}
                                          for phase in ("before","after")}}}},
        "wrong_name_probe": {"name_probes": {**evidence["name_probes"],
            "index": evidence["name_probes"]["offset"]}},
        "missing_dynamic_input": {"checks": [
            {**item, "changed_inputs": ["Adjusted",17,-4.5,"Other"]} if item["mode"] == "dynamic-series-edited" else item
            for item in checks
        ]},
        "stale_named_series": {"checks": [
            {**item, "changed_chart": item["chart"]} if item["mode"] == "named-series-edited" else item
            for item in checks
        ]},
        "changed_array_expression": {"checks": [
            {**item, "areas": {**item["areas"], "F2": "{=SUM(A2:A4+B2:B4)}"}}
            if item["mode"] == "arrays-edited" else item for item in checks
        ]},
        "stale_array_member": {"checks": [
            {**item, "members": [item["members"][0],
                [6, item["after"][1][1], *item["members"][1][2:]], item["members"][2]]}
            if item["mode"] == "arrays-saved" else item for item in checks
        ]},
        "unrepaired_cycle": {"checks": [
            {**item, "after": item["before"]} if item["mode"] == "formula-errors-saved" else item
            for item in checks
        ]},
        "stale_precedent": {"checks": [
            {**item,"changed":item["recalculated"]} if item["mode"] == "functions-1900-edited" else item
            for item in checks
        ]},
        "stale_reader_report": {"reader_report_sha256": "0" * 64},
        "stale_scoped_formula": {"checks": [
            {**item, "after": item["before"]} if item["mode"] == "scopes-edited" else item
            for item in checks
        ]},
        "wrong_spill_anchor": {"checks": [
            {**item, "stages": {**item["stages"], "opened": {**item["stages"]["opened"], "C2": 6}}}
            if item["mode"] == "spill-blocked" else item for item in checks
        ]},
        "stale_spill": {"checks": [
            {**item, "stages":{**item["stages"], "restored":item["stages"]["opened"]}}
            if item["mode"] == "spill-restored" else item for item in checks
        ]},
        "stale_pivot_refresh": {"checks": [
            {**item, "changed": item["opened"]} if item["mode"] == "report-pivots-edited" else item
            for item in checks
        ]},
        "stale_cross_sheet_series": {"checks": [
            {**item, "changed_chart": item["chart"]} if item["mode"] == "linked-series-edited" else item
            for item in checks
        ]},
        "stale_series": {"checks": [
            {**item, "changed_chart": item["chart"]} if item["mode"] == "drawing-areas-edited" else item
            for item in checks
        ]},
        "stale_drawing_area": {"checks": [
            {**item, "areas": [[2, 3, 4, 34], [6, 39, 8, 42]]} if item["mode"] == "drawing-areas-edited" else item
            for item in checks
        ]},
        "lost_rich_run": {"checks": [
            {**item, "colors": [{**item["colors"][0], "opened": [2, 7]}]}
            if item["mode"] == "rich-roundtrip" else item for item in checks
        ]},
        "stale_color_filter": {"checks": [
            {**item, "colors": [{**tab, "changed_color": tab["opened"]} for tab in item["colors"]]}
            if item["mode"] == "colored-replaced" else item for item in checks
        ]},
        "date_epoch_drift": {"checks": [
            {**item, "first_february": 45323} if item["mode"] == "grouped-1904-edited" else item
            for item in checks
        ]},
        **{name: {"checks": [{**item, **change} if item["mode"] == mode else item for item in checks]}
           for name, mode, change in [
               ("stale_date_style", "dates-1904", {"edited_display":"1904-03-31 12:00:00.000"}),
               ("stale_date_serial", "dates-1900", {"reopened":[[0, 1]] * 7}),
               ("missing_text_zeroes", "values", {"reopened_text":["", "", "123"]}),
               ("wrong_empty_type", "values-roundtrip", {"empty_string_after_save":"numeric"}),
               ("stale_value_copy", "values", {"saved_sha256":"0" * 64}),
           ]},
        "stale_date_group": {"checks": [
            {**item, "changed_date": item["reapplied"]} if item["mode"] == "grouped-1900-regrouped" else item
            for item in checks
        ]},
        "stale_rank_threshold": {"checks": [
            {**item, "changed_score": item["opened"]} if item["mode"] == "ranked-edited" else item
            for item in checks
        ]},
        "manual_row_lost": {"checks": [
            {**item, "hidden_rows": [12]} if item["mode"] == "filtered-cleared" else item
            for item in checks
        ]},
        "exposed_hidden_tab": {"checks": [
            {**item, "tabs": [*item["tabs"], "Internal"]} if item["mode"] == "visibility" else item
            for item in checks
        ]},
        "cross_sheet_note": {"checks": [
            {**item, "notes": {**item["notes"], "Unchanged": item["notes"]["Sparse"]}}
            if item["mode"] == "sparse-structure" else item for item in checks
        ]},
        "lost_reopened_note": {"checks": [
            {**item, "reopened_notes": {**item["reopened_notes"], "Sparse": item["reopened_notes"]["Sparse"][1:]}}
            if item["mode"] == "notes-edited" else item for item in checks
        ]},
        "stale_note_resave": {"checks": [
            {**item, "saved_sha256": "0"*64} if item["mode"] == "notes-edited" else item for item in checks
        ]},
        "missing_mode": {"checks": checks[:-1]},
        "duplicate_mode": {"checks": checks + checks[:1]},
        "failed_check": {"checks": [{**checks[0], "result": "failed"}, *checks[1:]]},
        "mismatched_input": {"checks": [{**checks[0], "sha256": "0" * 64}, *checks[1:]]},
    }
    report["rejected_controls"] = []
    for name, mutation in controls.items():
        try:
            link_readers(folder, standard, {**evidence, **mutation})
        except AssertionError:
            report["rejected_controls"].append(name)
        else:
            raise AssertionError(f"Invalid evidence accepted: {name}")
    report["inputs"] = {name: digest(folder / name) for name in ("evidence.json", "calc-evidence.json")}
    report["libreoffice"] = evidence["version"]
    seen, layouts = {}, {}
    expected_ids = [f"ID{i:03d}" for i in range(1, 91) if i != 2]
    for item in evidence["checks"]:
        mode = item["mode"]
        if not mode.startswith(("print", "visibility", "filtered", "grouped-", "colored", "rich-", "drawing-areas")):
            continue
        pdf = folder / (mode + "-lo.pdf")
        check = Comparison(file=pdf.name, sha256=item["pdf_sha256"], stage="pdf")
        check.expect("sha256", digest(pdf), item["pdf_sha256"])
        with pymupdf.open(pdf) as doc:
            pages = [page.get_text() for page in doc]
            if mode.startswith("rich-"):
                spans = [span for block in doc[0].get_text("dict")["blocks"]
                         for line in block.get("lines", []) for span in line["spans"]]
                for color, expected in [(0x3366FF, ["blue", "blue", "two"]), (0xDD2233, ["one"])]:
                    text = " ".join(s["text"] for s in spans if s["color"] == color)
                    check.at(page=1, rgb=f"{color:06x}").expect(
                        "colored words", sorted(re.findall("[A-Za-z]+", text)), expected, axes=("word",))
            if mode.startswith("drawing-areas"):
                report.setdefault("drawing_boxes", {})[mode] = drawing_pages(doc, pages)
                continue
        if mode.startswith(("colored", "rich-")):
            check.expect("pages", len(pages), len(item["colors"]))
            label = "RUN" if mode.startswith("rich-") else "SHADE"
            for index, (page, steps) in enumerate(zip(pages, item["colors"]), 1):
                check.at(page=index).expect("visible labels", re.findall(label + r"\d+", page),
                                            [f"{label}{r}" for r in steps["opened"]], axes=("row",))
            report.setdefault("color_execution", {}).update(check_colors(item))
            continue
        if mode.startswith("grouped-"):
            check.expect("pages", len(pages), 1)
            labels = "JANEND FEBSTART LEAPDAY OTHER MINUTE AFTERMIN BLANKROW STRINGROW LOOKALIKE OLD".split()
            check.at(page=1).expect("date labels", re.findall(r"\b(?:" + "|".join(labels) + r")\b", pages[0]),
                                    [labels[r-2] for r in item["opened"]], axes=("row",))
            result = {key: item[key] for key in ("opened", "reapplied", "changed_date", "cleared")}
            result["reapplied_correctly"] = item["reapplied"] == item["opened"]
            result["changed_correctly"] = item["changed_date"] == [r for r in item["opened"] if r != 3]
            report.setdefault("date_execution", {})[mode] = result
            continue
        if mode.startswith("filtered"):
            check.expect("pages", len(pages), 1)
            counts = dict(OUTSIDE=1, PASSA=1, PASSB=1, BLANK=1, TOTAL=1, MANUAL=0)
            counts["133"] = 1
            counts.update(dict.fromkeys(("BYVALUE", "BYLOW", "BYHIGH"), int(mode == "filtered-cleared")))
            for marker, count in counts.items():
                check.at(page=1, label=marker).expect("occurrences", pages[0].count(marker), count)
            if mode != "filtered-cleared":
                shift = int(mode == "filtered-edited")
                # A consumer discrepancy is never a successful criteria execution.
                result = {key: [r - shift for r in item[key]]
                          for key in ("hidden_rows", "reapplied", "changed_score", "cleared")}
                result["reapplied_correctly"] = result["reapplied"] == result["hidden_rows"]
                result["changed_correctly"] = result["changed_score"] == [4, 6, 9, 11]
                result["cleared_correctly"] = result["cleared"] == [6, 11]
                report.setdefault("filter_execution", {})[mode] = result
            continue
        if mode.startswith("visibility"):
            check.expect("pages", len(pages), len(item["tabs"]))
            for index, (tab, text) in enumerate(zip(item["tabs"], pages), 1):
                for label in [tab.upper(), "HIDDENINPUT", "DEEPINPUT"] + (["28"] if tab == "Overview" else []):
                    check.at(page=index, sheet=tab, label=label).expect(
                        "present", label in text, label in (tab.upper(), "28"))
            report.setdefault("visible_tabs", {})[mode] = item["tabs"]
            continue
        layouts[mode] = item["layout"]
        if len(pages) < 3:
            check.expect("pages", len(pages), {"min":3})
        offset = int(mode.endswith("-edited"))
        index = 0 if offset else len(pages)-1
        other = pages.pop(index)
        check.at(page=index+1).expect("EXCLUDED", "EXCLUDED" in other, True)
        check.at(page=index+1).expect("ID0", "ID0" in other, False)
        seen[mode] = []
        start = 0
        for number, page in enumerate(pages, offset+1):
            here = check.at(page=number)
            here.expect("REPEAT count", page.count("REPEAT"), 1)
            here.expect("heading before first ID", page.find("REPEAT") < page.find("ID0"), True)
            here.expect("excluded text", re.findall(r"OUTSIDE|HIDDEN_COL|AFTER|EXCLUDED|7000|(?<!7)123", page), [])
            ids = re.findall(r"ID[0-9]{3}", page)
            here.expect("row IDs", ids, expected_ids[start:start+len(ids)], axes=("row",))
            start += len(ids)
            seen[mode].append(len(ids))
            last = number == len(pages)+offset
            here.expect("LAST count", page.count("LAST"), int(last))
            if last:
                here.expect("total 7123", "7123" in page, True)
        check.expect("row count", start, len(expected_ids))
    boxes = report["drawing_boxes"]
    for page, (before, after) in enumerate(zip(boxes["drawing-areas"], boxes["drawing-areas-edited"], strict=True), 1):
        for rgb, bounds in before.items():
            Comparison(file="drawing-areas-edited-lo.pdf", stage="pixels", page=page, rgb=rgb).expect(
                "bounds and count", after[rgb], bounds)
    report["rank_execution"] = {
        item["mode"]: {key: item[key] for key in ("opened", "reapplied", "changed_score", "changed_correctly", "cleared")}
        for item in checks if item["mode"].startswith("ranked")
    }
    outcomes = report["filter_execution"]
    assert outcomes["filtered"] == outcomes["filtered-edited"], outcomes
    report["filter_differences"] = [
        mode for group in ("filter_execution", "rank_execution", "date_execution", "color_execution")
        for mode, steps in report[group].items()
        if any(not value for key, value in steps.items() if key.endswith("_correctly"))
    ]
    report["filter_execution_result"] = "differences" if report["filter_differences"] else "passed"
    print("LibreOffice filter execution compared with source (original row numbers)", outcomes)
    for mode in ("print", "print-default"):
        assert layouts[mode] == layouts[mode + "-edited"], layouts
        assert seen[mode] == seen[mode + "-edited"], seen
    control = layouts["print-large-edited"]
    assert control["points"] == 12 and control["row_height"] > layouts["print-default"]["row_height"], layouts
    assert seen["print-large-edited"][0] < seen["print-default"][0], seen
    report["layouts"] = layouts
    report["visible_rows_by_page"] = seen
    print("Verified LibreOffice PDF row counts", seen)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Office checks require Python assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--require-value-preservation", action="store_true",
                        help="Reject early date display differences and loss of empty text at any stage")
    parser.add_argument("--require-formula-execution", action="store_true",
                        help="Require all Calc recalculations to match independent formula expectations")
    parser.add_argument("--require-filter-execution", action="store_true",
                        help="Fail if Calc reapplication, color, date or score edits or clearing differ from expected rows")
    parser.add_argument("--require-thread-preservation", action="store_true",
                        help="Fail if Calc drops replies or mentions, even when the visible preview survives")
    parser.add_argument("--excel-drawings", action="store_true",
                        help="Compare Excel PDF output for the two disjoint drawing area workbooks")
    args = parser.parse_args()
    folder = args.folder
    if args.excel_drawings:
        if args.require_filter_execution or args.require_formula_execution or args.require_thread_preservation or args.require_value_preservation:
            parser.error("Choose one consumer per run")
        drawing_results = {}
        for stem in ("drawing-areas", "drawing-areas-edited"):
            path = folder / (stem + "-excel.pdf")
            with pymupdf.open(path) as doc:
                drawing_results[stem] = drawing_pages(doc, [p.get_text() for p in doc])
        assert drawing_results["drawing-areas"] == drawing_results["drawing-areas-edited"], drawing_results
        print("Verified Excel drawing areas", drawing_results)
        sys.exit(0)
    output = folder / ("values-evidence-strict.json" if args.require_value_preservation else
                       "threads-evidence-strict.json" if args.require_thread_preservation else
                       "formula-evidence-strict.json" if args.require_formula_execution else
                       "print-evidence-strict.json" if args.require_filter_execution else "print-evidence.json")
    summary = {"reader": pymupdf.VersionBind, "script_sha256": digest(Path(__file__)), "result": "incomplete"}
    summary["require_value_preservation"] = args.require_value_preservation
    summary["require_thread_preservation"] = args.require_thread_preservation
    summary["require_filter_execution"] = args.require_filter_execution
    summary["require_formula_execution"] = args.require_formula_execution
    with comparison_report(output, summary):
        verify(folder, summary)
        if args.require_value_preservation and summary["value_differences"]:
            raise AssertionError(f"LibreOffice value differences: {summary['value_differences']}")
        if args.require_thread_preservation:
            losses = {mode: item["missing"] for mode,item in summary["threads"].items() if item["missing"]}
            if losses:
                raise AssertionError(f"LibreOffice lost thread data: {losses}")
        if args.require_formula_execution and summary["formula_execution_result"] != "passed":
            raise AssertionError(f"LibreOffice formula execution differed at {formula_mismatches(summary)}")
        if args.require_filter_execution and summary["filter_execution_result"] != "passed":
            raise AssertionError(f"LibreOffice filter execution differed: {summary['filter_differences']}")
