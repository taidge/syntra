"""Independent Writer acceptance using LibreOffice's UNO Python.

Run with LibreOffice's Python: check-writer-revisions-lo.py SOFFICE FILE.docx native|imported
"""
import argparse
import faulthandler
import hashlib
import json
import platform
import os
from pathlib import Path
import shutil
import sys
import office_process
import office_observation
import worksheet_values
import subprocess
import tempfile
import time
import threading
import uuid
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import uno
from com.sun.star.beans import PropertyValue
from com.sun.star.connection import NoConnectException


STEP_TIMEOUT = 120
SHUTDOWN_GRACE = 15


def option(name, value):
    result = PropertyValue()
    result.Name, result.Value = name, value
    return result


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


class OfficeProfile(tempfile.TemporaryDirectory):
    # contextlib's generator wrapper assigns __traceback__ on exit. PyUNO
    # interprets that as a UNO property write and masks the original error.
    def cleanup(self):
        # Windows can release a child's memory-mapped profile files after its
        # launcher exits. Give those handles time to close before retrying.
        for attempt in range(30):
            try:
                return super().cleanup()
            except OSError as error:
                if (not isinstance(error, PermissionError) and getattr(error,"winerror",None) != 145) or attempt == 29:
                    raise
                time.sleep(0.2)


def shutdown(desktop, process, stop, grace=5, record=lambda *_, **__: None):
    # Bound the bridge call separately. Once terminate() has returned there
    # must never be a second waiter or a competing kill during normal exit.
    end = time.monotonic() + SHUTDOWN_GRACE - 1
    accepted = False
    timed_out = False
    if desktop is not None and process.poll() is None:
        def interrupt():
            nonlocal timed_out
            timed_out = True
            try:
                record("bridge timeout")
            finally:
                stop()

        timer = threading.Timer(grace, interrupt)
        timer.start()
        try:
            try:
                accepted = desktop.terminate()
            except Exception as error:
                record("disconnected", error=repr(error))
        finally:
            timer.cancel()
            timer.join()
    if timed_out:
        accepted = False
    elif not accepted and (desktop is None or process.poll() is None):
        stop()
    record("accepted" if accepted else "forced")
    try:
        args = {"changed": record} if os.name == "nt" else {}
        process.wait(timeout=max(0, end - time.monotonic()), **args)
    except subprocess.TimeoutExpired:
        record("shutdown timeout")
        stop()
        raise
    record("reaped")
    if timed_out:
        raise TimeoutError("LibreOffice did not answer the shutdown request")
    if not accepted:
        raise RuntimeError("LibreOffice shutdown was not accepted")
    if process.poll() != 0:
        raise RuntimeError(f"LibreOffice exited abnormally after accepting shutdown ({process.returncode})")


def verify(soffice, path, sample, accept, *, scope_output=None, rounds=1, observe=None, playback_groups=(), boundary_group=None, windowed=False):
    traces = set()
    if sample == "playback":
        # Invalidate old evidence even when the new application fails to start.
        reports = path.parent / "windowed" if windowed else path.parent
        reports.mkdir(exist_ok=True)
        traces = {reports / (source.stem + ".session.jsonl") for source in (path, *playback_groups)}
        for trace in traces:
            trace.write_bytes(b"")
    if extra_trace := os.environ.get("SYNTRA_UNO_LIFECYCLE"):
        traces.add(Path(extra_trace).resolve())
    interactive = sample in ("playback", "sounds")
    with OfficeProfile(prefix="syntra-writer-review-") as profile:
        directory = Path(profile)
        address = f"pipe,name=syntra_{uuid.uuid4().hex};urp;StarOffice.ComponentContext"
        installation = office_process.create_profile(directory)
        env = {**os.environ, "SAL_DISABLESKIA": "1"} if interactive else None
        if sample == "sounds":
            # Consecutive fades can crash the Windows GL context at show start.
            # Keep the transition itself: removing it also silences the pulse.
            env["SAL_DISABLEGL"] = "1"
        process = office_process.start(
            [soffice, "--nologo" if interactive else "--headless", "--norestore", "--nodefault",
             "-env:UserInstallation=" + installation.as_uri(), f"--accept={address}"],
            env=env)
        launched = time.monotonic()

        def record(stage, snapshot=None, **details):
            event = json.dumps(dict(sample=sample, stage=stage, elapsed_ms=round((time.monotonic()-launched)*1000), **details,
                                    **(snapshot if snapshot is not None else process.snapshot())))
            print("LibreOffice lifecycle", event, flush=True)
            for trace in traces:
                with open(trace, "a", encoding="utf8") as log:
                    print(event, file=log)

        def stop():
            try:
                record("stop requested")
            finally:
                process.stop()

        expired = None
        watchdog = None

        def timeout(label):
            nonlocal expired
            expired = label
            print("LibreOffice timeout in", label, flush=True)
            stop()

        def monitor(label):
            nonlocal watchdog
            # Bound each open, its operations and disposal. A long batch of
            # responsive documents must not exhaust the next file's deadline.
            if watchdog is not None:
                watchdog.cancel()
                watchdog.join()
                if expired is not None:
                    raise TimeoutError(f"LibreOffice stalled during {expired}")
            # Killing soffice does not always release a blocked PyUNO call.
            # The native timer can dump the stalled stack and exit even when
            # the Python timer cannot acquire the GIL. Each step resets both.
            faulthandler.dump_traceback_later(STEP_TIMEOUT + SHUTDOWN_GRACE, exit=True)
            watchdog = threading.Timer(STEP_TIMEOUT, timeout, args=(label,))
            watchdog.start()

        desktop = None
        monitor("startup")
        try:
            local = uno.getComponentContext()
            resolver = local.ServiceManager.createInstanceWithContext("com.sun.star.bridge.UnoUrlResolver", local)
            # Use the same deadline for startup and for a blocked resolve.
            # Counting attempts makes the limit depend on the transport.
            while expired is None:
                if process.poll() is not None:
                    raise RuntimeError(f"LibreOffice exited before connecting ({process.returncode})")
                try:
                    context = resolver.resolve("uno:" + address)
                    break
                except NoConnectException:
                    time.sleep(0.1)
            else:
                raise TimeoutError("LibreOffice UNO startup deadline expired")
            services = context.ServiceManager
            paths = services.createInstanceWithContext("com.sun.star.util.PathSubstitution", context)
            actual = paths.substituteVariables("$(user)", True)
            if not Path(uno.fileUrlToSystemPath(actual)).resolve().is_relative_to(directory.resolve()):
                raise RuntimeError("Unexpected LibreOffice user profile")
            desktop = services.createInstanceWithContext("com.sun.star.frame.Desktop", context)
            if sample == "playback":
                from impress_playback import group_cases
                record("connected", windowed=windowed, cases=[name for source in (path, *playback_groups)
                                           for name in group_cases(source.stem)])
            else:
                record("connected")
            dispatcher = services.createInstanceWithContext("com.sun.star.frame.DispatchHelper", context)

            def load(file, *, read_only=False, extra=()):
                monitor(file.name)
                print("Opening", file.name, flush=True)
                options = (option("Hidden", not interactive), option("Silent", True), option("ReadOnly", read_only))
                doc = desktop.loadComponentFromURL(file.as_uri(), "_blank", 0, options + extra)
                if doc is None:
                    raise RuntimeError(f"Could not open {file}")
                return doc

            toolkit = services.createInstanceWithContext("com.sun.star.awt.Toolkit", context)
            provider = services.createInstanceWithContext("com.sun.star.configuration.ConfigurationProvider", context)
            config = provider.createInstanceWithArguments("com.sun.star.configuration.ConfigurationAccess",
                                                            (option("nodepath", "/org.openoffice.Setup/Product"),))
            if sample == "scope":
                from series_scope import observe
                observe(path, directory, load, toolkit, config.ooSetupVersionAboutBox, scope_output, rounds)
                return
            if sample == "fonts":
                from writer_fonts_uno import observe
                observe(path, directory, load, option, config.ooSetupVersionAboutBox)
                return
            if sample in ("boundaries", "breaks"):
                if sample == "breaks":
                    from writer_breaks import observe
                else:
                    from functools import partial
                    from writer_boundaries import observe
                    observe = partial(observe, group=boundary_group)
                observe(path, directory, load, option, toolkit, dispatcher, config.ooSetupVersionAboutBox)
                return
            if sample == "review":
                from writer_review import observe
                observe(path, directory, load, option, toolkit, dispatcher, config.ooSetupVersionAboutBox)
                return
            if observe is not None and not interactive:
                observe(load, option, toolkit, config.ooSetupVersionAboutBox)
                return
            if sample == "external":
                # Only the linked, macro-free fixtures. Never open the VBA packages.
                report = {"version": config.ooSetupVersionAboutBox, "files": {}}
                safe = (option("MacroExecutionMode", 0), option("UpdateDocMode", 0), option("AsTemplate", False))
                for ext in ("docx", "xlsx", "pptx"):
                    file = path / ("linked." + ext)
                    doc = load(file, read_only=True, extra=safe)
                    if ext == "docx":
                        content = doc.Text.String.splitlines()
                    elif ext == "xlsx":
                        content = [*doc.Sheets.ElementNames, doc.Sheets.getByIndex(0).DrawPage.Count]
                    else:
                        page, = doc.DrawPages
                        content = [page.getByIndex(0).String]
                    report["files"][ext] = dict(sha256=hashlib.sha256(file.read_bytes()).hexdigest(),
                                                content=content, read_only=doc.isReadonly())
                    doc.close(True)
                    toolkit.processEventsToIdle()
                (path/"external-reader.json").write_text(json.dumps(report, indent=2), encoding="utf8")
                return
            if sample == "pages":
                from impress_pages import observe
                observe(path, directory, load, option, toolkit, config.ooSetupVersionAboutBox)
                return
            if sample == "calc":
                def export_copy(document, filename, filter_name):
                    # Keep LibreOffice's temporary files and lock files inside
                    # this run's private profile, including after a forced stop.
                    check.step("export", output=filename)
                    staged = directory / filename
                    document.storeToURL(staged.as_uri(), (option("FilterName", filter_name),))
                    output = path.parent / filename
                    shutil.copyfile(staged, output)
                    return hashlib.sha256(output.read_bytes()).hexdigest()

                report = {"scope": "CSV text and inference with formula evaluation off, XLSX cell types, formats, serials, save and recalculation",
                          "version": config.ooSetupVersionAboutBox, "os": platform.platform(),
                          "result": "incomplete", "checks": []}
                evidence = path.parent / "calc-evidence.json"
                report["script_sha256"] = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
                reader_report = path.parent / "evidence.json"
                if reader_report.exists():
                    report["reader_report_sha256"] = hashlib.sha256(reader_report.read_bytes()).hexdigest()
                report["observation_sha256"] = office_observation.digest()
                report["values_sha256"] = hashlib.sha256(Path(worksheet_values.__file__).read_bytes()).hexdigest()

                def save():
                    evidence.write_text(json.dumps(report, indent=2), encoding="utf-8")

                save()

                def sheet_notes(document):
                    result = {}
                    for title in document.Sheets.ElementNames:
                        check.step("notes", sheet=title)
                        annotations = document.Sheets.getByName(title).Annotations
                        # Some Calc versions return an empty annotation.String
                        # even when the shape and saved note contain text.
                        result[title] = [
                            [note.Position.Row, note.Position.Column, note.Author, note.AnnotationShape.String]
                            for note in (annotations.getByIndex(i) for i in range(annotations.Count))
                        ]
                    return result

                device = toolkit.createScreenCompatibleDevice(1, 1)
                report["available_fonts"] = sorted({font.Name for font in device.getFontDescriptors()})
                assert report["available_fonts"], "No fonts reported by LibreOffice"
                for mode in ("infer", "text", "auto-bom", "auto-plain", "sparse-structure", "notes-edited", "threads", "threads-edited", "threads-direct", "values", "values-roundtrip", "layout-swapped", "layout-edited", "layout-axis", "layout-undo", "layout-redo", "layout-peer-undo", "layout-peer-redo", "sorted-undo", "sorted-redo", "fixed-undo", "fixed-redo", "split-row-undo", "split-row-redo", "split-col-undo", "split-col-redo", "rules", "rules-roundtrip", "print", "print-edited", "print-default", "print-default-edited", "print-large-edited", "scopes", "scopes-edited", "visibility", "visibility-edited", "filtered", "filtered-edited", "filtered-cleared", "ranked", "ranked-edited", "ranked-low", "ranked-bottom", "drawing-areas", "drawing-areas-edited", "spill", "spill-grown", "spill-shrunk", "spill-blocked", "spill-restored", "report-pivots", "report-pivots-edited", "linked-series", "linked-series-edited", "named-series", "named-series-last", "named-series-edited", "dynamic-series", "dynamic-series-edited", "index-series", "index-series-edited", "colored", "colored-edited", "colored-replaced", "colored-defaults", "rich-colors", "rich-roundtrip", "formula-errors", "formula-errors-saved", "arrays", "arrays-saved", "arrays-edited", *[f"functions-{epoch}{stage}" for epoch in (1900, 1904) for stage in ("", "-recalculated", "-edited")], *[f"grouped-{system}{stage}" for system in (1900, 1904) for stage in ("", "-edited", "-regrouped")], "dates-1900", "dates-1904"):
                    name = "fields.csv" if mode in {"infer", "text", "auto-bom", "auto-plain"} else mode + ".xlsx"
                    source = path.parent / name
                    item = {"fixture": name, "mode": mode, "result": "failed"}
                    report["checks"].append(item)
                    started = time.perf_counter()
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
                        check = office_observation.Observation(load, toolkit, item, save)
                        with check.open(copy, extra=extra, discard=True) as doc:
                            sheet = doc.Sheets.getByIndex(0)
                            def cell(address, tab=None):
                                target = sheet if tab is None else tab
                                check.step("read", sheet=target.Name, cell=address)
                                return target.getCellRangeByName(address)

                            def check_titles():
                                rows, cols = sheet.getTitleRows(), sheet.getTitleColumns()
                                check.expect("row titles", (sheet.getPrintTitleRows(), rows.StartRow, rows.EndRow), (True, 0, 0))
                                check.expect("column titles", (sheet.getPrintTitleColumns(), cols.StartColumn, cols.EndColumn), (True, 0, 0))

                            check.step("read", sheet=sheet.Name)
                            if mode.startswith(("filtered", "ranked", "grouped-")) and mode != "filtered-cleared":
                                # Round-tripping a UNO FilterDescriptor can collapse date groups
                                # and lists. Reapply Calc's original database range in place.
                                database = doc.getPropertyValue("UnnamedDatabaseRanges").getByTable(0)
                                item["execution"] = "database.refresh"
                            if name == "fields.csv":
                                rows = cell("A1:C2").DataArray
                                item["values"] = rows
                                item["formula_type"] = cell("A2").Type.value
                                check.expect("value", rows[0][0], "001" if mode == "text" else 1, cell="A1")
                                check.expect("value", rows[0][1].replace("\r\n", "\n"), 'a,"b"\nc', cell="B1")
                                check.expect("value", rows[0][2], "", cell="C1")
                                for col, value, wanted in zip("ABC", rows[1], ("=1+2", "\u4e2d", "last"), strict=True):
                                    check.expect("value", value, wanted, cell=col+"2")
                                check.expect("type", item["formula_type"], "TEXT")
                            elif mode.startswith("arrays"):
                                edited = mode == "arrays-edited"
                                check.expect("value", cell('A2').Value, 5 if edited else 2)
                                areas = ["C2:D4", "E2:E4", "F2", "G2:G4", "H2:H4"]
                                item["areas"] = {area: cell(area).getArrayFormula() for area in areas}
                                for address, formula in item["areas"].items():
                                    check.expect("array formula present", bool(formula), True, cell=address)
                                def read_arrays():
                                    doc.calculateAll()
                                    results = []
                                    for row in "234":
                                        values = []
                                        for col in "CDEFGH":
                                            result = cell(col + row)
                                            check.expect("type", result.Type.value, "FORMULA")
                                            check.expect("formula result type", result.FormulaResultType2, 4 if result.Error else 1)
                                            values.append(f"err:{result.Error}" if result.Error else result.Value)
                                        results.append(values)
                                    return results
                                item["before"] = read_arrays()
                                cell("A2").Value = 2 if edited else 5
                                item["after"] = read_arrays()
                                cell("B3").Value = 10
                                item["members"] = read_arrays()
                                cell("B3").Value = 6
                                doc.calculateAll()
                                item["resaved_sha256"] = export_copy(doc, mode+"-lo.xlsx", "Calc MS Excel 2007 XML")
                            elif mode.startswith("formula-errors"):
                                other = cell("A1", doc.Sheets.getByName("Other"))
                                check.expect("type", other.Type.value, "FORMULA")

                                def read_errors(stage, expected):
                                    doc.calculateAll()
                                    values = []
                                    for col, wanted in zip("ABCEF", expected[:5], strict=True):
                                        result = cell(col + "1")
                                        check.expect("type", result.Type.value, "FORMULA")
                                        check.expect("formula result type", result.FormulaResultType2, 4 if result.Error else 1)
                                        values.append(f"err:{result.Error}" if result.Error else result.Value)
                                        check.expect(stage, values[-1], wanted)
                                    check.step("read", sheet="Other", cell="A1")
                                    values.append(f"err:{other.Error}" if other.Error else other.Value)
                                    check.expect(stage, values[-1], expected[5])
                                    item[stage] = values

                                read_errors("before", ["err:522", "err:525", 17, "err:522", 6, "err:522"])
                                other.Value = 8
                                cell("B1").Formula = "=ABS(D1)"
                                read_errors("after", [9, 4, 4, 18, 6, 8])
                            elif mode.startswith("functions-"):
                                check.expect("sheets", doc.Sheets.ElementNames, ('Tests',))
                                edited = mode.endswith("-edited")
                                check.expect("value", cell('A2').Value, 12 if edited else 4)
                                def read_functions():
                                    import datetime
                                    start = datetime.datetime.now().isoformat()
                                    doc.calculateAll()
                                    results = {}
                                    for address in ["C3", *[f"{c}{r}" for r in range(2,25) for c in "DEFG"]]:
                                        result = cell(address)
                                        check.expect("type", result.Type.value, "FORMULA")
                                        results[address] = [result.FormulaResultType2, result.Error, result.Value, result.String]
                                    return {"start": start, "end": datetime.datetime.now().isoformat(), "cells": results}
                                item["recalculated"] = read_functions()
                                cell("A2").Value = 4 if edited else 12
                                item["changed"] = read_functions()
                            elif mode.startswith("spill"):
                                item.update(execution="calculateAll", formula=cell("C2").Formula,
                                            dependent=cell("F1").Formula, stages={})
                                def result(address):
                                    c = cell(address)
                                    if c.Error:
                                        return f"err:{c.Error}"
                                    if c.Type.value == "EMPTY" or not c.String:
                                        return None
                                    return c.String if c.Type.value == "TEXT" or address == "J2" else c.Value
                                addresses = ["A1","B1","F1","F2","H2","H3","J2"] + [
                                    f"{col}{row}" for row in range(2,7) for col in "CD"]
                                for stage, rows in (("opened",None), ("grown",3), ("shrunk",1), ("five",5), ("restored",5)):
                                    if rows:
                                        cell("A1").Value = rows
                                    if stage == "restored":
                                        if mode != "spill-restored":
                                            cell("D6").String = ""
                                        cell("B1").Value = 3
                                    doc.calculateAll()
                                    toolkit.processEventsToIdle()
                                    item["stages"][stage] = {addr:result(addr) for addr in addresses}
                            elif mode.startswith("report-pivots"):
                                item["execution"] = "DataPilotTable.refresh"
                                check.expect("sheets", doc.Sheets.ElementNames, ('Data', 'Sum', 'Count', 'Average'))
                                def read_reports(refresh):
                                    result = {}
                                    for index in (1,2,3):
                                        tab = doc.Sheets.getByIndex(index)
                                        check.step("refresh" if refresh else "read", sheet=tab.Name, pivot=0)
                                        check.expect("pivot count", tab.DataPilotTables.Count, 1)
                                        table = tab.DataPilotTables.getByIndex(0)
                                        if refresh:
                                            table.refresh()
                                        toolkit.processEventsToIdle()
                                        source_range = table.SourceRange
                                        data = tab.getCellRangeByName("A1:B10").DataArray
                                        check.expect("heading", data[0][0], "Channel", cell="A1")
                                        check.expect("heading", data[1][0], "State", cell="A2")
                                        headers = [i for i, row in enumerate(data) if row[0] == "Region"]
                                        check.expect("Region count", len(headers), 1, cell="A1:A10")
                                        header, = headers
                                        result[tab.Name] = dict(channel=data[0][1],
                                            range=[source_range.Sheet, source_range.StartColumn, source_range.StartRow,
                                                   source_range.EndColumn, source_range.EndRow],
                                            rows=[list(row) for row in data[header+1:] if row != ("","")])
                                    return result
                                item["opened"] = read_reports(False)
                                cell("B3").Value = 50
                                cell("B8").Value = 8
                                cell("D6").String = "Open"
                                cell("C7").String = "Web"
                                doc.calculateAll()
                                item["changed"] = read_reports(True)
                            elif mode.startswith(("linked-series","named-series","dynamic-series","index-series")):
                                check.expect("sheet name", sheet.Name, "Report")
                            elif mode in ("sparse-structure", "notes-edited", "threads", "threads-edited", "threads-direct"):
                                item["notes"] = sheet_notes(doc)
                                saved = path.parent / (mode + "-lo.xlsx")
                                check.step("save", output=saved.name)
                                doc.storeAsURL(saved.as_uri(), (option("FilterName", "Calc MS Excel 2007 XML"),
                                                               option("Overwrite", True)))
                            elif mode.startswith("drawing-areas"):
                                shift = int(mode.endswith("-edited"))
                                item["areas"] = [[r.StartColumn, r.StartRow, r.EndColumn, r.EndRow]
                                                 for r in sheet.getPrintAreas()]
                                check.expect("areas", item['areas'], [[2, 3, 4, 34], [6 + shift, 39 + shift, 8 + shift, 42 + shift]])
                                check_titles()
                                item["drawings"] = sheet.DrawPage.Count
                                check.expect("drawings", item['drawings'], 7)
                            elif mode.startswith(("colored", "rich-")):
                                doc.calculateAll()
                                check.expect("sheets", doc.Sheets.ElementNames, ('Runs',) if mode.startswith('rich-') else ('Fill', 'Font'))
                                item["execution"] = "database.refresh"
                                item["colors"] = []
                                def visible_colors(tab):
                                    return [i for i in range(2, 9) if tab.Rows.getByIndex(i - 1).IsVisible]
                                for tab in doc.Sheets:
                                    item["colors"].append({"opened": visible_colors(tab)})
                            elif mode.startswith("grouped-"):
                                def visible_dates():
                                    return [i for i in range(2, 12) if sheet.Rows.getByIndex(i - 1).IsVisible]
                                doc.calculateAll()
                                area = cell("A1:B11")
                                item["opened"] = visible_dates()
                                item["first_february"] = cell("B3").Value
                                check.expect("first_february", item['first_february'], 43861 if '1904' in mode else 45323)
                                check.expect("type", cell("B10").Type.value, "TEXT")
                                check.expect("value", cell("B10").String, "2024-02-01")
                                check.expect("opened", item['opened'], [3, 6, 7] if mode.endswith('-regrouped') else [2, 3, 6, 8, 9] if mode.endswith('-edited') else [3, 4, 6, 8, 9], cell="A1:B11")
                            elif mode.startswith("ranked"):
                                expected = {
                                    "ranked": ([4, 5, 6], [3, 5]),
                                    "ranked-edited": ([3, 5], [4, 5, 6]),
                                    "ranked-low": ([8, 9, 10], [3, 8]),
                                    "ranked-bottom": ([8, 9, 10], [3, 8]),
                                }
                                initial, changed = expected[mode]
                                def visible_scores():
                                    return [i for i in range(3, 11) if sheet.Rows.getByIndex(i - 1).IsVisible]
                                area = cell("B2:C10")
                                item["opened"] = visible_scores()
                                check.expect("opened", item['opened'], initial)
                                descriptor = area.createFilterDescriptor(False)
                                fields = descriptor.getFilterFields()
                                check.expect("filter fields", [f.Field for f in fields], [1])
                                item["operator"] = fields[0].Operator.value
                                item["amount"] = fields[0].NumericValue
                                check.expect("filter", (item["operator"], item["amount"]),
                                             ("BOTTOM_PERCENT", 25) if mode in {"ranked-low", "ranked-bottom"} else ("TOP_VALUES", 2))
                                database.refresh()
                                item["reapplied"] = visible_scores()
                                check.expect("reapplied", item['reapplied'], initial)
                                cell("C3").Value = 100.0 if mode == "ranked" else 0.0
                                database.refresh()
                                item["changed_score"] = visible_scores()
                                item["changed_correctly"] = item["changed_score"] == changed
                                if item["operator"] == "TOP_VALUES":
                                    check.expect("visible after change", item["changed_score"], changed, cell="B2:C10")
                                area.filter(area.createFilterDescriptor(True))
                                item["cleared"] = visible_scores()
                                check.expect("cleared", item["cleared"], list(range(3, 11)), cell="B2:C10")
                            elif mode.startswith("filtered"):
                                edited = mode != "filtered"
                                shift = int(edited)
                                cleared = mode == "filtered-cleared"
                                area = cell("B3:E10" if edited else "B2:D9")
                                total = cell("D11" if edited else "C10")
                                def hidden():
                                    return [i + 1 for i in range(11 + shift) if not sheet.Rows.getByIndex(i).IsVisible]
                                doc.calculateAll()
                                item["hidden_rows"] = hidden()
                                item["sum"] = total.Value
                                check.expect("total", (total.Type.value, total.Error, total.Value), ("FORMULA", 0, 133))
                                check.expect("hidden_rows", item['hidden_rows'], [7, 12] if cleared else [r + shift for r in (4, 5, 6, 9, 11)], cell="B3:E10" if edited else "B2:D9")
                            elif mode.startswith("visibility"):
                                edited = mode == "visibility-edited"
                                item["tabs"] = [n for n in doc.Sheets.getElementNames() if doc.Sheets.getByName(n).IsVisible]
                                check.expect("tabs", item['tabs'], ['Notes', 'Overview'] if edited else ['Overview', 'Notes'])
                                total = cell("B1", doc.Sheets.getByName("Overview"))
                                doc.calculateAll()
                                item["before"] = total.Value
                                check.expect("total", (total.Type.value, total.Error, total.Value), ("FORMULA", 0, 18))
                                doc.Sheets.getByName("Internal").getCellRangeByName("B2" if edited else "B1").Value = 21
                                doc.calculateAll()
                                item["after"] = total.Value
                                check.expect("total", (total.Error, total.Value), (0, 28), sheet="Overview", cell="B1")
                            elif mode.startswith("scopes"):
                                edited = mode == "scopes-edited"
                                expected = ("East", "West", "Report") if edited else ("West", "East", "Report")
                                check.expect("sheets", doc.Sheets.getElementNames(), expected)
                                addresses = (("West", "B1"), ("East", "B2" if edited else "B1"),
                                             ("Report", "B1"), ("West", "C1"))
                                refs = [cell(addr, doc.Sheets.getByName(n)) for n, addr in addresses]
                                for stage, values in (("before", [5, 18, 72, 8]), ("after", [5, 28, 72, 18])):
                                    if stage == "after":
                                        cell("A2" if edited else "A1", doc.Sheets.getByName("East")).Value = 17
                                    doc.calculateAll()
                                    item[stage] = [ref.Value for ref in refs]
                                    for (title, address), ref, wanted in zip(addresses, refs, values, strict=True):
                                        check.step(stage, sheet=title, cell=address)
                                        check.expect("formula", (ref.Type.value, ref.Error, ref.Value), ("FORMULA", 0, wanted))
                            elif mode.startswith("print"):
                                edited = mode.endswith("-edited")
                                sheet = doc.Sheets.getByName("O'Brien, FY")
                                doc.calculateAll()
                                anchor = sheet.getCellRangeByName("C4" if edited else "B3")
                                row = sheet.Rows.getByIndex(3 if edited else 2)
                                item["layout"] = {"font": anchor.CharFontName, "points": anchor.CharHeight,
                                                  "row_height": row.Height, "optimal_height": row.OptimalHeight}
                                item["formula_result"] = cell("E92" if edited else "D91").Value
                                check.expect("formula_result", item['formula_result'], 7123)
                                check.step("print", sheet=sheet.Name)
                                check.expect("visible", sheet.Rows.getByIndex(4 if edited else 3).IsVisible, False, row=5 if edited else 4)
                                check.expect("visible", sheet.Columns.getByIndex(3 if edited else 2).IsVisible, False, column="D" if edited else "C")
                                item["areas"] = [(r.StartColumn, r.StartRow, r.EndColumn, r.EndRow) for r in sheet.getPrintAreas()]
                                check.expect("areas", item['areas'], [(2, 3, 4, 92)] if edited else [(1, 2, 3, 91)])
                                check_titles()
                            elif mode.startswith("rules"):
                                rules = cell("A1").ConditionalFormat
                                styles = doc.StyleFamilies.getByName("CellStyles")
                                item["rules"] = [(rule.Formula1, styles.getByName(rule.StyleName).CellBackColor)
                                                 for rule in (rules.getByIndex(i) for i in range(rules.Count))]
                                item["validations"] = [(v.Type.value, v.Formula1, v.ShowErrorMessage)
                                                       for v in (cell("B1").Validation, cell("C1").Validation)]
                                check.expect("rules", item["rules"], [("20", 0x008844), ("10", 0xFFAA00)], cell="A1")
                                check.expect("validations", item['validations'], [('LIST', '"Open";"Closed"', True), ('CUSTOM', 'C1>A1', True)], cell="B1:C1")
                            elif mode.startswith("split-"):
                                rows = "-row-" in mode
                                redo = mode.endswith("-redo")
                                indexes = (4, 6, 8) if redo else (3, 4, 5)
                                addresses = [f"B{i}" if rows else f"{chr(64+i)}2" for i in indexes]
                                item["remote"] = {key: cell(key).Value for key in addresses}
                                for key, wanted in zip(addresses, [3, 5, 7], strict=True):
                                    check.expect("remote", item["remote"][key], wanted, cell=key)
                                target = ("F13" if redo else "F9") if rows else ("M6" if redo else "I6")
                                doc.calculateAll()
                                check.expect("value", cell(target).Value, 40)
                                check.expect("value", cell("A1").Value, 42)
                                cell(target).Value = 80
                                doc.calculateAll()
                                item["recalculated"] = cell("A1").Value
                                check.expect("recalculated", item['recalculated'], 82)
                            elif mode.startswith("fixed-"):
                                redo = mode == "fixed-redo"
                                last = 4 if redo else 5
                                doc.calculateAll()
                                item["rows"] = cell(f"A2:B{last}").DataArray
                                check.expect("rows", item['rows'], ((40, 9876), (10, ''), (60, '')) if redo else ((10, ''), (20, ''), (40, 9876), (60, '')))
                                check.expect("value", cell('C1').Value, 62)
                                cell(f"A{last}").Value = 75
                                doc.calculateAll()
                                item["recalculated"] = cell("C1").Value
                                check.expect("recalculated", item['recalculated'], 77)
                            elif mode.startswith("sorted"):
                                redo = mode == "sorted-redo"
                                first = 3 if redo else 2
                                total = cell(f"D{first-1}")
                                doc.calculateAll()
                                item["rows"] = cell(f"B{first}:B{first+1}").DataArray
                                check.expect("rows", item['rows'], ((333,), (222,)) if redo else ((222,), (333,)))
                                check.expect("value", cell("C3").Value, 9876)
                                check.expect("total", total.Value, 555, cell=f"D{first-1}")
                                cell(f"B{first}").Value = 10
                                doc.calculateAll()
                                item["recalculated"] = total.Value
                                check.expect("value", total.Value, 232 if redo else 343, cell=f"D{first-1}")
                            elif mode.startswith("layout"):
                                edited = mode != "layout-swapped"
                                shifted = mode in ("layout-axis", "layout-redo", "layout-peer-redo")
                                name_in_book = "Sales FY" if edited else "Source"
                                item["sheets"] = doc.Sheets.ElementNames
                                check.expect("sheets", item['sheets'], (name_in_book, 'Summary', 'Limit') if edited else ('Summary', name_in_book, 'Limit'))
                                source_sheet = doc.Sheets.getByName(name_in_book)
                                if mode.startswith("layout-peer-"):
                                    item["peer"] = cell("C21" if shifted else "B20", source_sheet).Value
                                    check.expect("peer", item['peer'], 9876)
                                check.expect("merged", cell("B2:D2" if shifted else "A1:C1", source_sheet).IsMerged, True)
                                check.expect("limit", cell("XFD1048576", doc.Sheets.getByName("Limit")).Value, 77)
                                summary = cell("A1", doc.Sheets.getByName("Summary"))
                                doc.calculateAll()
                                item["initial"] = summary.Value
                                check.expect("value", summary.Value, 43)
                                source_sheet.getCellRangeByName("E5001" if shifted else "D5000").Value = 85
                                doc.calculateAll()
                                item["recalculated"] = summary.Value
                                check.expect("value", summary.Value, 86)
                            elif mode.startswith("values"):
                                cells = [cell(f"{col}1") for col in "ABCDEFGH"]
                                item["types"] = [c.Type.value for c in cells]
                                item["formatted"] = [c.String for c in cells]
                                check.expect("type", cells[0].Type.value, "EMPTY", cell="A1")
                                check.expect("formatted", item["formatted"][:3], ["", "", "00123"], cell="A1:C1")
                                check.expect("type", cells[2].Type.value, "TEXT", cell="C1")
                                check.expect("value", cells[3].Value, 1, cell="D1")
                                check.expect("value", cells[4].Value, 0, cell="E1")
                                check.expect("has error", cells[5].Error != 0, True, cell="F1")
                                check.expect("value", cells[6].Value, 0.125, cell="G1")
                                check.expect("value", cells[7].Value, 1250000, cell="H1")
                                for col, c, wanted in zip("GH", cells[6:], ["12.50%", "1.25E+06"], strict=True):
                                    check.expect("formatted", c.String.replace(",", ".").replace(" ", ""), wanted, cell=col+"1")
                            else:
                                doc.calculateAll()
                                values = cell("A1:B7").DataArray
                                item["values"] = values
                                item["formatted"] = [cell(f"A{i}").String for i in range(1, 8)]
                                expected = "1904-03-02" if mode == "dates-1904" else "1900-03-01"
                                check.expect("formatted", item["formatted"][5].replace(",", "."), expected + " 00:00:00.123", cell="A6")
                                check.expect("formatted", item["formatted"][6][:19], expected + " 12:00:00", cell="A7")
                                # Preserve the observed display mismatch without altering Excel serials.
                                if mode == "dates-1900":
                                    item["display_differences"] = [
                                        {"serial": serial, "excel": excel, "calc": item["formatted"][i][:10]}
                                        for i, serial, excel in [(1, 1, "1900-01-01"), (2, 59, "1900-02-28"), (3, 60, "1900-02-29")]
                                        if not item["formatted"][i].startswith(excel)
                                    ]
                                else:
                                    check.expect("date", item["formatted"][2][:10], "1904-02-29", cell="A3")
                                check.expect("len(values)", len(values), 7)
                                serials = worksheet_values.SERIALS
                                for i, ((a, b), serial) in enumerate(zip(values, serials, strict=True), 1):
                                    check.expect("serial", a, serial, tolerance=1e-10, cell=f"A{i}")
                                    check.expect("serial", b, a + 1, tolerance=1e-10, cell=f"B{i}")
                                # A5 and A6 start with identical millisecond formats.
                                locale = uno.createUnoStruct("com.sun.star.lang.Locale")
                                locale.Language, locale.Country = "en", "US"
                                formats = doc.NumberFormats
                                pattern = "YYYY-MM-DD HH:MM"
                                key = formats.queryKey(pattern, locale, True)
                                if key == -1:
                                    key = formats.addNew(pattern, locale)
                                check.expect("format changed", key != cell("A5").NumberFormat, True)
                                cell("A5").NumberFormat = key
                                cell("A5").Value = 90.5
                                doc.calculateAll()
                                item["edited"] = cell("B5").Value
                                check.expect("edited", item['edited'], 91.5)
                            if mode.startswith(("visibility", "print", "filtered", "grouped-", "colored", "rich-", "drawing-areas")):
                                item["pdf_sha256"] = export_copy(doc, mode + "-lo.pdf", "calc_pdf_Export")
                            if mode.startswith(("drawing-areas", "linked-series", "named-series", "dynamic-series", "index-series")):
                                # Leave the print comparison untouched. Read the live chart,
                                # not the worksheet range or the exported chart cache.
                                check.step("chart", sheet=sheet.Name)
                                check.expect("chart count", sheet.Charts.Count, 1)
                                chart_name, = sheet.Charts.ElementNames
                                chart = sheet.Charts.getByName(chart_name).EmbeddedObject
                                def chart_data():
                                    check.step("chart", sheet=sheet.Name, chart=chart_name)
                                    doc.calculateAll()
                                    toolkit.processEventsToIdle()
                                    data = chart.Data
                                    return dict(series=data.getColumnDescriptions(), categories=data.getRowDescriptions(),
                                                values=[[v if v == v else None for v in row] for row in data.getData()])
                                item["chart"] = chart_data()
                                if mode.startswith(("linked-series","named-series","dynamic-series","index-series")):
                                    moved = mode.endswith("-edited")
                                    inputs = doc.Sheets.getByName("Q2's Net" if moved and not mode.startswith(("dynamic-series","index-series")) else "Q1's Data")
                                    if mode.startswith(("dynamic-series","index-series")):
                                        inputs.getCellRangeByName("C5" if moved else "B4").Value = 31
                                        if mode.startswith("index-series"):
                                            markers = doc.Sheets.getByName("Places")
                                            markers.getCellRangeByName("B5" if moved else "B4").Value = 1
                                            item["markers"] = [markers.getCellRangeByName(f"B{r}").Value for r in range(2,6)]
                                    inputs.getCellRangeByName("C1" if moved else "B1").String = "Adjusted"
                                    inputs.getCellRangeByName("D3" if moved else "C3").Value = -4.5
                                    doc.Sheets.getByName("Places").getCellRangeByName("A3").String = "Other"
                                else:
                                    cell("A3").String = "South"
                                    cell("B3").Value = -7.5
                                item["changed_chart"] = chart_data()
                                if mode.startswith(("dynamic-series","index-series")):
                                    item["internal_provider"] = chart.hasInternalDataProvider()
                                    item["changed_inputs"] = [
                                        inputs.getCellRangeByName("C1" if moved else "B1").String,
                                        inputs.getCellRangeByName("C5" if moved else "B4").Value,
                                        inputs.getCellRangeByName("D3" if moved else "C3").Value,
                                        doc.Sheets.getByName("Places").getCellRangeByName("A3").String,
                                    ]
                            if mode.startswith(("colored", "rich-")):
                                if mode.startswith("colored-"):
                                    item["resaved_sha256"] = export_copy(doc, mode + "-lo.xlsx", "Calc MS Excel 2007 XML")
                                for i, steps in enumerate(item["colors"]):
                                    tab = doc.Sheets.getByIndex(i)
                                    database = doc.getPropertyValue("UnnamedDatabaseRanges").getByTable(i)
                                    database.refresh()
                                    steps["reapplied"] = visible_colors(tab)
                                    target = tab.getCellRangeByName("B8" if mode == "colored-defaults" else "B4")
                                    target.CellBackColor = 0xDD2233
                                    target.CharColor = 0
                                    database.refresh()
                                    steps["changed_color"] = visible_colors(tab)
                                    area = tab.getCellRangeByName("A1:B8")
                                    area.filter(area.createFilterDescriptor(True))
                                    steps["cleared"] = visible_colors(tab)
                            if mode.startswith("grouped-"):
                                descriptor = area.createFilterDescriptor(False)
                                check.expect("filter present", bool(descriptor.getFilterFields()), True, cell="A1:B11")
                                database.refresh()
                                item["reapplied"] = visible_dates()
                                cell("B3").Value -= 1
                                database.refresh()
                                item["changed_date"] = visible_dates()
                                area.filter(area.createFilterDescriptor(True))
                                item["cleared"] = visible_dates()
                            if mode.startswith("filtered"):
                                descriptor = area.createFilterDescriptor(False)
                                fields = descriptor.getFilterFields()
                                item["filter_fields"] = [field.Field for field in fields]
                                check.expect("filter present", bool(fields), not cleared, cell="B3:E10" if edited else "B2:D9")
                                if not cleared:
                                    # Keep the initial PDF independent of a consumer's reapplication semantics.
                                    database.refresh()
                                    item["reapplied"] = hidden()
                                    cell("D6" if edited else "C5").Value = 15.0
                                    doc.calculateAll()
                                    check.expect("value", total.Value, 143, cell="D11" if edited else "C10")
                                    database.refresh()
                                    item["changed_score"] = hidden()
                                    area.filter(area.createFilterDescriptor(True))
                                    item["cleared"] = hidden()
                                    check.expect("row hidden", 11 + shift in item["cleared"], True, row=11 + shift)
                            if mode.startswith(("dates", "values")):
                                saved = path.parent / "calc-readback" / name
                                saved.parent.mkdir(exist_ok=True)
                                check.step("save", output=saved.name)
                                doc.storeAsURL(saved.as_uri(), (option("FilterName", "Calc MS Excel 2007 XML"),))
                        if mode in ("sparse-structure", "notes-edited", "threads", "threads-edited", "threads-direct"):
                            item["saved_sha256"] = hashlib.sha256(saved.read_bytes()).hexdigest()
                            with check.open(saved, read_only=True, stage="reopen") as reopened:
                                item["reopened_notes"] = sheet_notes(reopened)
                        if mode.startswith("values"):
                            item["saved_sha256"] = hashlib.sha256(saved.read_bytes()).hexdigest()
                            with check.package(saved):
                                item["empty_string_after_save"] = worksheet_values.check_strings(saved, check)
                            with check.open(saved, read_only=True, stage="reopen") as reopened:
                                sheet = reopened.Sheets.getByIndex(0)
                                cells = [cell(address) for address in ("A1", "B1", "C1")]
                                item["reopened_types"] = [c.Type.value for c in cells]
                                item["reopened_text"] = [c.String for c in cells]
                                check.expect("types", item["reopened_types"], item["types"][:3], cell="A1:C1")
                                check.expect("text", item["reopened_text"], ["", "", "00123"], cell="A1:C1")
                        if mode.startswith("dates"):
                            edited = worksheet_values.edited_rows()
                            with check.package(saved):
                                item["saved_sha256"] = worksheet_values.check_saved_dates(saved, mode, check)
                            with check.open(saved, read_only=True, stage="reopen") as reopened:
                                reopened.calculateAll()
                                sheet = reopened.Sheets.getByIndex(0)
                                item["reopened"] = cell("A1:B7").DataArray
                                item["edited_display"] = cell("A5").String
                                day = "1904-03-31" if mode == "dates-1904" else "1900-03-30"
                                check.expect("formatted", item["edited_display"], day + " 12:00")
                                for i, (actual, wanted) in enumerate(zip(item["reopened"], edited, strict=True), 1):
                                    for col, x, y in zip("AB", actual, wanted, strict=True):
                                        check.expect("serial", x, y, tolerance=1e-10, cell=f"{col}{i}")
                        item["result"] = "passed"
                    except Exception as exc:
                        item["error"] = repr(exc)
                        print(mode, repr(exc), flush=True)
                    item["elapsed_ms"] = round((time.perf_counter() - started) * 1000, 3)
                    save()
                    if expired is not None:
                        break
                if expired is None:
                    import series_probe
                    report["probe_sha256"] = hashlib.sha256(Path(series_probe.__file__).read_bytes()).hexdigest()
                    report["name_probes"] = series_probe.observe(path.parent/"named-series.xlsx", directory, load, toolkit)
                report["result"] = "passed" if expired is None and all(i["result"] == "passed" for i in report["checks"]) else "failed"
                if expired is not None:
                    report["timeout"] = expired
                save()
                assert report["result"] == "passed", evidence
                return
            if sample == "sounds":
                observe(directory, load, option, toolkit, config.ooSetupVersionAboutBox)
                return
            if sample == "playback":
                from impress_playback import play, cases, verify_group
                failures = []
                options = (option("Preview", True),) if windowed else ()
                for source in (path, *playback_groups):
                    failed = False
                    for copy, negative in cases(source, directory):
                        name = copy.stem
                        report = reports / (name + "-evidence.json")
                        doc = load(copy, read_only=True, extra=options)
                        monitor("Impress presentation " + name)
                        try:
                            play(doc, toolkit, copy, report, config.ooSetupVersionAboutBox, negative,
                                 windowed=windowed)
                        except AssertionError as error:
                            # Keep the failing trace and exercise the remaining
                            # cases. Never accept a partial playback group.
                            failed = True
                            failures.append((name, str(error)))
                            print("Playback failure", name, str(error)[:200], flush=True)
                        finally:
                            record("closing", case=name)
                            doc.close(True)
                            toolkit.processEventsToIdle()
                            digest = hashlib.sha256(report.read_bytes()).hexdigest() if report.is_file() else None
                            record("closed", case=name, evidence_sha256=digest)
                    if not failed:
                        verify_group(source, directory, reports, "LibreOffice Impress", capturing=True, windowed=windowed)
                if failures:
                    raise AssertionError(failures)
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
            primary = sys.exc_info()[1]
            try:
                watchdog.cancel()
                watchdog.join()
                faulthandler.dump_traceback_later(SHUTDOWN_GRACE, exit=True)
                record("shutdown", timeout=expired, error=repr(primary) if primary is not None else None)
                shutdown(desktop if expired is None else None, process, stop, record=record)
            except Exception as cleanup:
                if primary is None and expired is None:
                    raise
                print("LibreOffice cleanup failed:", repr(cleanup), flush=True)
            finally:
                process.close()
                faulthandler.cancel_dump_traceback_later()
            if expired is not None:
                raise TimeoutError(f"LibreOffice stalled during {expired}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("fixture", type=Path)
    parser.add_argument("sample", choices=["native", "imported", "fixture", "smoke", "playback", "sounds", "calc", "variants", "external", "pages", "review", "boundaries", "breaks", "fonts", "scope"])
    parser.add_argument("--boundary-group", help="isolate the main batch or one parallel table stem")
    parser.add_argument("--windowed", action="store_true", help="Run mask transitions in a preview window")
    parser.add_argument("--also", nargs="+", default=[], help="More slideshow groups from the same fixture folder")
    parser.add_argument("--scope-output", type=Path, help="New JSONL file for the scope experiment")
    parser.add_argument("--rounds", type=int, default=1, help="Repeated opens per scope case")
    args = parser.parse_args()
    if args.boundary_group is not None and args.sample != "boundaries":
        parser.error("--boundary-group requires boundaries")
    if (args.also or args.windowed) and args.sample != "playback":
        parser.error("--also and --windowed require playback")
    if args.sample == "scope":
        if not args.scope_output or args.rounds < 1 or args.fixture.name != "named-series.xlsx":
            parser.error("scope needs named-series.xlsx, --scope-output and a positive round count")
    elif args.scope_output or args.rounds != 1:
        parser.error("--scope-output and --rounds apply only to scope")
    if not __debug__:
        parser.error("Assertions required")
    if args.sample == "sounds" and (os.name != "nt" or not args.fixture.is_dir()):
        parser.error("Sound playback requires a Windows desktop and the Office fixture folder")
    if args.sample == "sounds":
        from transition_playback import impress
        folder = args.fixture.resolve()
        impress(folder, lambda observe: verify(args.soffice, folder, "sounds", True, observe=observe))
        raise SystemExit(0)
    if args.sample == "external":
        verify(args.soffice, args.fixture.resolve(), "external", True)
        raise SystemExit(0)
    if args.sample == "variants":
        from office_variants import generate
        folder = args.fixture.resolve()
        generate(folder, lambda observe: verify(args.soffice, folder, "variants", True, observe=observe))
        raise SystemExit(0)
    if args.sample == "playback":
        if os.name != "nt":
            parser.error("Playback requires Windows")
        from impress_playback import GROUPS, masks, group_cases
        names = [args.fixture.stem, *args.also]
        if args.fixture.suffix != ".pptx" or len(set(names)) != len(names) or not set(names) <= (GROUPS.keys() | masks.EFFECTS.keys()):
            parser.error("Expected a generated slideshow fixture: " + ", ".join(GROUPS))
        if args.windowed and not set(names) <= masks.EFFECTS.keys():
            parser.error("--windowed requires individual mask transitions")
        expanded = [case for name in names for case in group_cases(name)]
        if len(set(expanded)) != len(expanded):
            parser.error("Playback groups would overwrite the same case")
    for accept in ((True,) if args.sample in ("playback", "calc", "pages", "review", "boundaries", "breaks", "fonts", "scope") else (True, False)):
        verify(args.soffice, args.fixture.resolve(), args.sample, accept,
               scope_output=args.scope_output, rounds=args.rounds, boundary_group=args.boundary_group,
               windowed=args.windowed, playback_groups=[args.fixture.resolve().with_name(name + ".pptx") for name in args.also])
