"""Independent Writer acceptance using LibreOffice's UNO Python.

Run with LibreOffice's Python: check-writer-revisions-lo.py SOFFICE FILE.docx native|imported
"""
import argparse
import hashlib
import json
import platform
from contextlib import contextmanager
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import tempfile
import time
import threading
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import uno
from com.sun.star.beans import PropertyValue
from com.sun.star.connection import NoConnectException


def option(name, value):
    result = PropertyValue()
    result.Name, result.Value = name, value
    return result


def check_saved_dates(file, mode, rows):
    with ZipFile(file) as package:
        props = ET.fromstring(package.read("xl/workbook.xml")).find("{*}workbookPr")
        epoch = props.get("date1904", "0") if props is not None else "0"
        assert epoch in (("1", "true") if mode == "dates-1904" else ("0", "false")), epoch
        sheet = ET.fromstring(package.read("xl/worksheets/sheet1.xml"))
        cells = {c.get("r"): c for c in sheet.iterfind(".//{*}c")}
        for i, row in enumerate(rows, 1):
            for column, value in zip("AB", row):
                c = cells[f"{column}{i}"]
                assert c.get("t", "n") == "n"
                assert abs(float(c.findtext("{*}v")) - value) < 1e-10, c.get("r")
            assert cells[f"B{i}"].findtext("{*}f") == f"A{i}+1"
    return hashlib.sha256(file.read_bytes()).hexdigest()


def whole_body(document):
    paragraphs = document.Text.createEnumeration()
    result = []
    while paragraphs.hasMoreElements():
        element = paragraphs.nextElement()
        if element.supportsService("com.sun.star.text.TextTable"):
            for address in element.getCellNames():
                result.append(element.getCellByName(address).String)
        else:
            result.append(element.String)
    return result


@contextmanager
def isolated_profile():
    temporary = tempfile.TemporaryDirectory(prefix="syntra-writer-review-")
    try:
        yield Path(temporary.name)
    finally:
        # Windows can release a child's memory-mapped profile files after its
        # launcher exits. Give those handles time to close before retrying.
        for attempt in range(30):
            try:
                temporary.cleanup()
                break
            except OSError as error:
                if (not isinstance(error, PermissionError) and getattr(error,"winerror",None) != 145) or attempt == 29:
                    raise
                time.sleep(0.2)


def verify(soffice, path, sample, accept):
    with isolated_profile() as directory:
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        address = f"socket,host=127.0.0.1,port={port};urp;StarOffice.ComponentContext"
        # An updater restart loses the private UserInstallation argument.
        user = directory / "profile" / "user"
        user.mkdir(parents=True)
        (user / "registrymodifications.xcu").write_text(
            '<oor:items xmlns:oor="http://openoffice.org/2001/registry">'
            '<item oor:path="/org.openoffice.Office.Update/Update">'
            '<prop oor:name="Enabled" oor:op="fuse"><value>false</value></prop>'
            '</item></oor:items>', encoding="utf-8")
        process = subprocess.Popen([soffice, "--nologo" if sample == "playback" else "--headless", "--norestore", "--nodefault",
                                    "-env:UserInstallation=" + (directory / "profile").as_uri(),
                                    f"--accept={address}"],
                                   env={**os.environ, "SAL_DISABLESKIA":"1"} if sample == "playback" else None,
                                   creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
                                   start_new_session=os.name != "nt")


        def stop():
            # The profile and both files belong to this one headless instance.
            # Stop its launcher and child even if UNO is busy disposing a view.
            if process.poll() is None:
                if os.name == "nt":
                    subprocess.run(["taskkill", "/pid", str(process.pid), "/t", "/f"],
                                   stdout=subprocess.DEVNULL, check=False)
                else:
                    os.killpg(process.pid, signal.SIGTERM)
                process.wait(timeout=5)

        expired = threading.Event()

        def timeout():
            expired.set()
            print("LibreOffice timeout in", stage, flush=True)
            stop()

        stage = "startup"
        watchdog = threading.Timer(120, timeout)
        watchdog.start()
        try:
            local = uno.getComponentContext()
            resolver = local.ServiceManager.createInstanceWithContext("com.sun.star.bridge.UnoUrlResolver", local)
            for _ in range(250):
                if process.poll() is not None:
                    raise RuntimeError(f"LibreOffice exited before connecting ({process.returncode})")
                try:
                    context = resolver.resolve("uno:" + address)
                    break
                except NoConnectException:
                    time.sleep(0.1)
            else:
                raise RuntimeError("LibreOffice UNO did not start")
            services = context.ServiceManager
            paths = services.createInstanceWithContext("com.sun.star.util.PathSubstitution", context)
            actual = paths.substituteVariables("$(user)", True)
            if not Path(uno.fileUrlToSystemPath(actual)).resolve().is_relative_to(directory.resolve()):
                raise RuntimeError("Unexpected LibreOffice user profile")
            desktop = services.createInstanceWithContext("com.sun.star.frame.Desktop", context)
            dispatcher = services.createInstanceWithContext("com.sun.star.frame.DispatchHelper", context)

            def load(file, *, read_only=False, extra=()):
                nonlocal stage
                stage = file.name
                print("Opening", file.name, flush=True)
                options = (option("Hidden", sample != "playback"), option("Silent", True), option("ReadOnly", read_only))
                doc = desktop.loadComponentFromURL(file.as_uri(), "_blank", 0, options + extra)
                if doc is None:
                    raise RuntimeError(f"Could not open {file}")
                return doc

            toolkit = services.createInstanceWithContext("com.sun.star.awt.Toolkit", context)
            provider = services.createInstanceWithContext("com.sun.star.configuration.ConfigurationProvider", context)
            config = provider.createInstanceWithArguments("com.sun.star.configuration.ConfigurationAccess",
                                                            (option("nodepath", "/org.openoffice.Setup/Product"),))
            if sample == "calc":
                report = {"scope": "CSV text and inference with formula evaluation off, XLSX cell types, formats, serials, save and recalculation",
                          "version": config.ooSetupVersionAboutBox, "os": platform.platform(),
                          "result": "incomplete", "checks": []}
                evidence = path.parent / "calc-evidence.json"
                for mode in ("infer", "text", "auto-bom", "auto-plain", "values", "values-roundtrip", "layout-swapped", "layout-edited", "layout-axis", "layout-undo", "layout-redo", "rules", "rules-roundtrip", "dates-1900", "dates-1904"):
                    name = mode + ".xlsx" if mode.startswith(("dates", "values", "layout", "rules")) else "fields.csv"
                    source = path.parent / name
                    item = {"fixture": name, "mode": mode, "result": "failed"}
                    report["checks"].append(item)
                    try:
                        copy = directory / name
                        shutil.copyfile(source, copy)
                        if mode.startswith("auto-"):
                            csv = copy.read_bytes().removeprefix(b"\xef\xbb\xbf")
                            copy.write_bytes(b"\xef\xbb\xbf" + csv if mode == "auto-bom" else csv)
                        item["sha256"] = hashlib.sha256(copy.read_bytes()).hexdigest()
                        extra = ()
                        if name == "fields.csv":
                            columns = "1/2/2/2/3/2" if mode == "text" else ""
                            charset = "" if mode.startswith("auto-") else "76"
                            extra = (option("FilterName", "Text - txt - csv (StarCalc)"),
                                     option("FilterOptions", f"44,34,{charset},1,{columns},0,false,true,true,false,false,0,false,false"))
                        doc = load(copy, extra=extra)
                        try:
                            sheet = doc.Sheets.getByIndex(0)
                            cell = sheet.getCellRangeByName
                            if name == "fields.csv":
                                rows = cell("A1:C2").DataArray
                                item["values"] = rows
                                item["formula_type"] = cell("A2").Type.value
                                assert rows[0][0] == ("001" if mode == "text" else 1), rows
                                assert rows[0][1].replace("\r\n", "\n") == 'a,"b"\nc' and rows[0][2] == "", rows
                                assert rows[1] == ("=1+2", "\u4e2d", "last") and cell("A2").Type.value == "TEXT", rows
                            elif mode.startswith("rules"):
                                rules = cell("A1").ConditionalFormat
                                styles = doc.StyleFamilies.getByName("CellStyles")
                                item["rules"] = [(rule.Formula1, styles.getByName(rule.StyleName).CellBackColor)
                                                 for rule in (rules.getByIndex(i) for i in range(rules.Count))]
                                item["validations"] = [(v.Type.value, v.Formula1, v.ShowErrorMessage)
                                                       for v in (cell("B1").Validation, cell("C1").Validation)]
                                assert item["rules"] == [("20", 0x008844), ("10", 0xFFAA00)], item
                                assert item["validations"] == [("LIST", '"Open";"Closed"', True),
                                                               ("CUSTOM", "C1>A1", True)], item
                            elif mode.startswith("layout"):
                                edited = mode != "layout-swapped"
                                shifted = mode in ("layout-axis", "layout-redo")
                                name_in_book = "Sales FY" if edited else "Source"
                                item["sheets"] = doc.Sheets.ElementNames
                                assert item["sheets"] == ((name_in_book, "Summary", "Limit") if edited
                                                          else ("Summary", name_in_book, "Limit"))
                                source_sheet = doc.Sheets.getByName(name_in_book)
                                assert source_sheet.getCellRangeByName("B2:D2" if shifted else "A1:C1").IsMerged
                                assert doc.Sheets.getByName("Limit").getCellRangeByName("XFD1048576").Value == 77
                                summary = doc.Sheets.getByName("Summary").getCellRangeByName("A1")
                                doc.calculateAll()
                                item["initial"] = summary.Value
                                assert summary.Value == 43
                                source_sheet.getCellRangeByName("E5001" if shifted else "D5000").Value = 85
                                doc.calculateAll()
                                item["recalculated"] = summary.Value
                                assert summary.Value == 86
                            elif mode.startswith("values"):
                                cells = [cell(f"{col}1") for col in "ABCDEFGH"]
                                item["types"] = [c.Type.value for c in cells]
                                item["formatted"] = [c.String for c in cells]
                                assert item["types"][0] == "EMPTY"
                                assert item["formatted"][:3] == ["", "", "00123"]
                                assert cells[2].Type.value == "TEXT"
                                assert cells[3].Value == 1 and cells[4].Value == 0 and cells[5].Error != 0
                                assert cells[6].Value == 0.125 and cells[7].Value == 1250000
                                assert [c.String.replace(",", ".").replace(" ", "") for c in cells[6:]] == [
                                    "12.50%", "1.25E+06"]
                            else:
                                doc.calculateAll()
                                values = cell("A1:B7").DataArray
                                item["values"] = values
                                item["formatted"] = [cell(f"A{i}").String for i in range(1, 8)]
                                expected = "1904-03-02" if mode == "dates-1904" else "1900-03-01"
                                assert item["formatted"][5].replace(",", ".") == expected + " 00:00:00.123"
                                assert item["formatted"][6].startswith(expected + " 12:00:00")
                                # Preserve the observed display mismatch without altering Excel serials.
                                if mode == "dates-1900":
                                    item["display_differences"] = [
                                        {"serial": serial, "excel": excel, "calc": item["formatted"][i][:10]}
                                        for i, serial, excel in [(1, 1, "1900-01-01"), (2, 59, "1900-02-28"), (3, 60, "1900-02-29")]
                                        if not item["formatted"][i].startswith(excel)
                                    ]
                                else:
                                    assert item["formatted"][2].startswith("1904-02-29")
                                assert len(values) == 7
                                for (a, b), serial in zip(values, (0, 1, 59, 60, 61, 61 + 123 / 86400000, 61.5)):
                                    assert abs(a - serial) < 1e-10 and abs(b - a - 1) < 1e-10, values
                                cell("A5").NumberFormat = cell("A6").NumberFormat
                                cell("A5").Value = 90.5
                                doc.calculateAll()
                                item["edited"] = cell("B5").Value
                                assert item["edited"] == 91.5
                            if mode.startswith(("dates", "values")):
                                saved = directory / (mode + "-saved.xlsx")
                                doc.storeAsURL(saved.as_uri(), (option("FilterName", "Calc MS Excel 2007 XML"),))
                        finally:
                            doc.setModified(False)
                            doc.close(True)
                            toolkit.processEventsToIdle()
                        if mode.startswith("values"):
                            item["saved_sha256"] = hashlib.sha256(saved.read_bytes()).hexdigest()
                            with ZipFile(saved) as package:
                                xml = ET.fromstring(package.read("xl/worksheets/sheet1.xml"))
                                cells = {c.get("r"): c for c in xml.iterfind(".//{*}c")}
                                strings = ET.fromstring(package.read("xl/sharedStrings.xml"))
                                assert cells["C1"].get("t") == "s"
                                assert strings[int(cells["C1"].findtext("{*}v"))].findtext("{*}t") == "00123"
                                blank = cells.get("B1")
                                if blank is None or (blank.get("t", "n") == "n" and blank.find("{*}v") is None):
                                    item["empty_string_after_save"] = "blank"
                                elif blank.get("t") == "s":
                                    assert strings[int(blank.findtext("{*}v"))].findtext("{*}t") == ""
                                    item["empty_string_after_save"] = "shared string"
                                else:
                                    assert blank.get("t") == "inlineStr" and blank.findtext("{*}is/{*}t") == ""
                                    item["empty_string_after_save"] = "inline string"
                        if mode.startswith("dates"):
                            edited = values[:4] + ((90.5, 91.5),) + values[5:]
                            item["saved_sha256"] = check_saved_dates(saved, mode, edited)
                            reopened = load(saved, read_only=True)
                            try:
                                reopened.calculateAll()
                                cell = reopened.Sheets.getByIndex(0).getCellRangeByName
                                item["reopened"] = cell("A1:B7").DataArray
                                item["edited_display"] = cell("A5").String
                                day = "1904-03-31" if mode == "dates-1904" else "1900-03-30"
                                assert item["edited_display"].startswith(day + " 12:00:00"), item["edited_display"]
                                for actual, wanted in zip(item["reopened"], edited, strict=True):
                                    assert all(abs(x - y) < 1e-10 for x, y in zip(actual, wanted, strict=True))
                            finally:
                                reopened.close(True)
                                toolkit.processEventsToIdle()
                        item["result"] = "passed"
                    except Exception as exc:
                        item["error"] = repr(exc)
                        print(mode, repr(exc), flush=True)
                    evidence.write_text(json.dumps(report, indent=2), encoding="utf-8")
                report["result"] = "passed" if all(i["result"] == "passed" for i in report["checks"]) else "failed"
                evidence.write_text(json.dumps(report, indent=2), encoding="utf-8")
                assert report["result"] == "passed", evidence
                return
            if sample == "playback":
                from impress_playback import play, cases, verify_group
                for copy, negative in cases(path, directory):
                    name = copy.stem
                    doc = load(copy, read_only=True)
                    stage = "Impress presentation " + name
                    try:
                        play(doc, toolkit, copy, path.parent / (name + "-evidence.json"),
                             config.ooSetupVersionAboutBox, negative)
                    finally:
                        doc.close(True)
                        toolkit.processEventsToIdle()
                verify_group(path, directory, path.parent, "LibreOffice Impress")
                return

            def check_sections(sections):
                sections.CurrentController.ViewCursor.jumpToLastPage()
                # Finish pagination and pending view events before closing.
                assert sections.CurrentController.PageCount >= 2
                toolkit.processEventsToIdle()
                paragraphs = sections.Text.createEnumeration()
                first, second = paragraphs.nextElement(), paragraphs.nextElement()
                assert (first.String, second.String) == ("Alpha", "Beta")
                assert second.PageNumberOffset == 7, second.PageNumberOffset
                styles = sections.StyleFamilies.getByName("PageStyles")
                chapter = styles.getByName(second.PageDescName)
                assert chapter.HeaderTextRight.String == "Chapter", chapter.HeaderTextRight.String
                assert chapter.HeaderTextLeft.String == "Verso", chapter.HeaderTextLeft.String
                print("Writer section restart and even/odd headers passed", flush=True)
            if sample == "smoke" and accept:
                for name in ("sections.docx", "imported-standard.xlsx", "imported-standard.pptx", "timeline.pptx"):
                    shutil.copyfile(path.parent / name, directory / name)
                for _ in range(3):
                    sections = load(directory / "sections.docx", read_only=True)
                    check_sections(sections)
                    sections.close(True)
                    toolkit.processEventsToIdle()
                calc = load(directory / "imported-standard.xlsx")
                sheet = calc.Sheets.getByName("Data")
                total = sheet.getCellRangeByName("C1")
                calc.calculateAll()
                assert total.Value == 35, (total.Formula, total.Value)
                sheet.getCellRangeByName("B2").Value = 40
                calc.calculateAll()
                assert total.Value == 65, (total.Formula, total.Value)
                calc.setModified(False)
                calc.close(True)
                slides = load(directory / "imported-standard.pptx")
                page = slides.DrawPages.getByIndex(0)
                assert page.Count == 5, page.Count
                assert page.getByIndex(0).String == "Rich title"
                slides.close(True)
                animation_doc = load(directory / "timeline.pptx", read_only=True)
                root = animation_doc.DrawPages.getByIndex(0).getAnimationNode()

                def children(node):
                    items = node.createEnumeration()
                    while items.hasMoreElements():
                        yield items.nextElement()

                sequence, = children(root)
                gate, = children(sequence)
                group, = children(gate)
                effects = [list(children(effect)) for effect in children(group)]
                assert [len(effect) for effect in effects] == [2, 1, 1]
                fade, motion = effects[0]
                assert motion.Type == 6 and motion.RepeatCount == 2
                assert [round(n.Duration * 1000) for n in (fade, motion, effects[1][0], effects[2][0])] == [600, 350, 700, 800]
                print("Impress compound effects, durations and repeats passed", flush=True)
                animation_doc.close(True)
                print("Calc recalculation and Impress slide content passed", flush=True)

            command = "Accept" if accept else "Reject"
            print(f"{command}: opening original", flush=True)
            original = directory / "source.docx"
            shutil.copyfile(path, original)
            doc = load(original)
            before = doc.Redlines.Count
            expected_count = {"native": 3, "smoke": 2}.get(sample, 5)
            if before != expected_count:
                raise AssertionError(f"LibreOffice saw {before} pending changes; expected {expected_count}")
            dispatcher.executeDispatch(doc.CurrentController.Frame, f".uno:{command}AllTrackedChanges", "", 0, ())
            if doc.Redlines.Count:
                raise AssertionError(f"{command} left {doc.Redlines.Count} changes")
            saved = directory / f"{command}.docx"
            doc.storeAsURL(saved.as_uri(), (option("FilterName", "Office Open XML Text"),))
            doc.close(True)
            print(f"{command}: reopening saved copy", flush=True)
            reopened = load(saved)
            expected = ["Review" if sample == "native" else ("Review final" if accept else "Review draft"),
                        "North+" if accept else "North", "South" if accept else "SouthX",
                        "Milestones", "Stage!" if accept else "Stage", "End." if sample == "imported" else "End"]
            if sample == "smoke":
                expected = ["Al\u4e2dpha", "Bet"] if accept else ["Alpha", "Beta"]
            actual = whole_body(reopened)
            assert actual == expected, (command, actual, expected)
            assert reopened.Redlines.Count == 0, command
            print(f"{command}: {before} -> {reopened.Redlines.Count}, {actual}", flush=True)
            reopened.close(True)
        finally:
            watchdog.cancel()
            watchdog.join()
            stop()
            if expired.is_set():
                raise TimeoutError(f"LibreOffice stalled during {stage}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("fixture", type=Path)
    parser.add_argument("sample", choices=["native", "imported", "fixture", "smoke", "playback", "calc"])
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions required")
    if args.sample == "playback" and (os.name != "nt" or args.fixture.name not in ("playback.pptx", "dependency.pptx", "cascade.pptx")):
        parser.error("Playback requires the generated playback.pptx, dependency.pptx or cascade.pptx on Windows")
    for accept in ((True,) if args.sample in ("playback", "calc") else (True, False)):
        verify(args.soffice, args.fixture.resolve(), args.sample, accept)
