"""Collect UNO page observations, then verify against actual rendered PDFs."""
from copy import deepcopy
import hashlib
from io import BytesIO
import json
from pathlib import Path
import platform
import shutil
import sys
from zipfile import ZipFile, ZipInfo
from office_comparison import Comparison, Difference, comparison_report


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def band_controls(source):
    """Keep all nine cells, fills and labels. Only unmerge C1:C2 or A3:B3."""
    part = "ppt/slides/slide1.xml"
    row = (b'rowSpan="2"', b'vMerge="1"')
    column = (b'gridSpan="2"', b'hMerge="1"')
    with ZipFile(source) as original:
        for mode, flags in (("open-row", row), ("open-column", column), ("open-both", row+column)):
            slide = original.read(part)
            for flag in flags:
                # Select single-attribute cells only. The top-left 2x2 is fixed.
                tag = b"<a:tc " + flag + b">"
                assert slide.count(tag) == 1, (source, tag)
                slide = slide.replace(tag, b"<a:tc>")
            payload = BytesIO()
            with ZipFile(payload, "w") as out:
                for entry in original.infolist():
                    # The collector and verifier may run on different operating systems.
                    info = ZipInfo(entry.filename)
                    info.create_system = 0
                    out.writestr(info, slide if entry.filename == part else original.read(entry))
            yield "merged-bands-" + mode, payload.getvalue()


def record_page(check, doc, index):
    check.step("read", slide=index+1)
    page = doc.DrawPages.getByIndex(index)
    shapes = []
    for i in range(page.Count):
        check.step("read", slide=index+1, shape=i+1)
        shape = page.getByIndex(i)
        # Shape.CharHeight is the shape default, not the text's effective size.
        cursor = shape.Text.createTextCursor()
        cursor.gotoStart(False)
        cursor.gotoEnd(True)
        shapes.append(dict(text=shape.String, font=cursor.CharFontName, points=cursor.CharHeight,
                           bold=cursor.CharWeight > 100, italic=cursor.CharPosture.value == "ITALIC",
                           color=cursor.CharColor,
                           bounds=[shape.Position.X, shape.Position.Y, shape.Size.Width, shape.Size.Height]))
    check.step("notes", slide=index+1)
    notes = page.NotesPage
    speakers = [s.String for s in (notes.getByIndex(i) for i in range(notes.Count))
                if s.ShapeType == "com.sun.star.presentation.NotesShape"]
    check.expect("notes shape count", len(speakers), 1)
    return dict(size=[page.Width, page.Height], shapes=shapes, notes=speakers[0])


def observe_labels(folder, directory, check, toolkit, option):
    result = {}
    for stage in ("", "-saved", "-edited"):
        deck = directory / ("label-positions"+stage+".pptx")
        shutil.copyfile(folder / deck.name, deck)
        with check.open(deck) as doc:
            toolkit.processEventsToIdle()
            check.step("chart", slide=1, shape=1)
            chart = doc.DrawPages[0][0].Model
            coord = chart.getFirstDiagram().getCoordinateSystems()[0]
            rows = []
            for series in coord.getChartTypes()[0].getDataSeries():
                row = []
                for index in range(4):
                    check.step("point", slide=1, shape=1, series=len(rows)+1, point=index+1)
                    point = series.getDataPointByIndex(index)
                    row.append(dict(position=point.LabelPlacement, value=point.Label.ShowNumber,
                                    category=point.Label.ShowCategoryName))
                rows.append(row)
            pdf = directory / (deck.name+".pdf")
            check.step("export", output=pdf.name)
            doc.storeToURL(pdf.as_uri(), (option("FilterName","impress_pdf_Export"),))
            shutil.copyfile(pdf, folder / pdf.name)
            result[deck.name] = dict(sha256=digest(deck), pdf_sha256=digest(pdf), labels=rows)
    return result


def observe_embedded(folder, directory, check, toolkit):
    from zipfile import ZipFile, ZipInfo
    result = {}
    for stage in ("saved", "edited"):
        name = "embedded-formulas-"+stage+".pptx"
        deck = directory / name
        shutil.copyfile(folder / name, deck)
        record = result[name] = dict(sha256=digest(deck))
        with check.open(deck) as doc:
            toolkit.processEventsToIdle()
            check.step("chart", slide=1, shape=1)
            data = doc.DrawPages[0][0].Model.Data
            record.update(values=[row[0] for row in data.getData()],
                          labels=list(data.getRowDescriptions()), series=list(data.getColumnDescriptions()))
        sheet = deck.with_suffix(".xlsx")
        with ZipFile(deck) as package:
            sheet.write_bytes(package.read("ppt/embeddings/chart1.xlsx"))
        record["workbook_sha256"] = digest(sheet)
        with check.open(sheet) as doc:
            check.step("embedded", sheet=doc.Sheets[1].Name, cell="D9:F9")
            cells = doc.Sheets[1].getCellRangeByName("D9:F9")
            inputs = doc.Sheets[0]
            check.step("embedded", sheet=inputs.Name, cell="G2:I2")
            totals = inputs.getCellRangeByName("G2:I2")
            doc.calculateAll()
            record["recomputed"] = list(cells.DataArray[0])
            record["selected"] = list(totals.DataArray[0])
            inputs.getCellRangeByName("B2").Value = 2 if stage == "edited" else 1
            inputs.getCellRangeByName("D8").Value = 5
            doc.calculateAll()
            record["changed"] = list(cells.DataArray[0])
            record["reselected"] = list(totals.DataArray[0])
    return result


def observe_scatter(folder, directory, check, toolkit, option):
    import math
    def series(cs):
        result = []
        for item in cs.getChartTypes()[0].getDataSeries():
            row = {}
            for seq in item.getDataSequences():
                values = list(seq.Values.Data)
                # Impress extends shorter vectors to a common table height.
                while values and math.isnan(values[-1]):
                    values.pop()
                row[seq.Values.Role] = values
            result.append(row)
        return result

    observed = {}
    for ext in ("pptx","xlsx"):
        for suffix in ("","-edited"):
            copy = directory / ("scatter-axes" + suffix + "." + ext)
            shutil.copyfile(folder / copy.name, copy)
            record = observed[copy.name] = dict(sha256=digest(copy))
            with check.open(copy) as doc:
                calc = ext == "xlsx"
                check.step("chart", **(dict(sheet=doc.Sheets[0].Name, chart=1) if calc else dict(slide=1, shape=1)))
                chart = doc.Sheets[0].Charts[0].EmbeddedObject if calc else doc.DrawPages[0][0].Model
                toolkit.processEventsToIdle()
                cs = chart.getFirstDiagram().getCoordinateSystems()[0]
                record["orientation"] = cs.getAxisByDimension(0,0).ScaleData.Orientation.value
                record["series"] = series(cs)
                pdf = directory / (copy.name + ".pdf")
                target = "calc_pdf_Export" if calc else "impress_pdf_Export"
                check.step("export", output=pdf.name)
                doc.storeToURL(pdf.as_uri(), (option("FilterName",target),))
                shutil.copyfile(pdf, folder / pdf.name)
                record["pdf_sha256"] = digest(pdf)
                if calc:
                    check.step("change", sheet=doc.Sheets[1].Name, cell="C2")
                    doc.Sheets[1].getCellRangeByName("C2").Value = -1.5
                    doc.calculateAll()
                    toolkit.processEventsToIdle()
                    record["changed"] = series(cs)
    return observed


def observe_sounds(folder, directory, check, option, toolkit):
    import uno
    results = {}
    for stem in ("transition-sounds", "transition-sounds-edited"):
        source = directory / (stem + ".pptx")
        shutil.copyfile(folder / source.name, source)
        saved = folder / (stem + "-lo.pptx")
        entry = results[stem] = dict(sha256=digest(source))
        for phase, path in (("opened", source), ("reopened", saved)):
            with check.open(path, stage=phase) as doc:
                check.expect("slide count", doc.DrawPages.Count, 4)
                entry[phase] = []
                for i in range(doc.DrawPages.Count):
                    check.step(phase, slide=i+1)
                    page = doc.DrawPages.getByIndex(i)
                    entry[phase].append(dict(sound=bool(page.Sound), loop=bool(page.LoopSound),
                                             advance_ms=round(page.HighResDuration*1000)))
                if phase == "opened":
                    check.step("save", output=saved.name)
                    doc.storeToURL(uno.systemPathToFileUrl(str(saved.resolve())), (
                        option("FilterName", "Impress MS PowerPoint 2007 XML"), option("Overwrite", True)))
                    entry["saved_sha256"] = digest(saved)
    return results


def verify_sounds(folder, observations, readers):
    import transition_sounds as suite
    assert readers["sounds_validator_sha256"] == digest(Path(suite.__file__))
    assert set(observations) == {Path(n).stem for n in (suite.SOURCE, suite.EDITED)}
    cases = [c for c in readers["cases"] if c["check"] == "sounds"]
    assert len(cases) == 8
    for case in cases:
        assert case["result"] == "passed" and case["expected_corruption_detected"]
        assert case["source_sha256"] == digest(folder/suite.SOURCE)
        assert case["sha256"] == digest(folder/suite.EDITED)
    results = {}
    for stem, row in observations.items():
        source, saved = folder/(stem+".pptx"), folder/(stem+"-lo.pptx")
        assert row["sha256"] == digest(source) and row["saved_sha256"] == digest(saved)
        edited = source.name == suite.EDITED
        original = suite.check(suite.unpack(source), edited)
        copy = suite.check(suite.unpack(saved), edited, consumer=True)
        assert original["wave_sha256"] == copy["wave_sha256"]
        changes = copy["differences"]
        for key in ("opened","reopened"):
            pages = row[key]
            assert [page["sound"] for page in pages] == [True,False,False,True]
            assert not any(page["loop"] for page in pages[1:])
            observed = pages[0]["advance_ms"]
            assert observed in ((4000,4500) if edited else (3000,))
            if observed == 4000:
                changes.append(key+"-advance-4500-to-4000")
            if not pages[0]["loop"]:
                changes.append(key+"-loop")
        results[stem] = dict(**row, **copy, result="differences" if changes else "passed")
    return results


def observe_transitions(folder, directory, check, toolkit):
    # Inspect the imported slideshow model. Static PDFs contain no timings.
    observations = {}
    for name in ("transitions", "timed_push", "push"):
        copy = directory / (name + ".pptx")
        shutil.copyfile(folder / copy.name, copy)
        with check.open(copy, read_only=True) as doc:
            rows = []
            for i in range(doc.DrawPages.Count):
                check.step("transition", slide=i+1)
                page = doc.DrawPages.getByIndex(i)
                rows.append(dict(mode=page.Change, after_ms=round(page.HighResDuration*1000),
                                 kind=page.TransitionType, subtype=page.TransitionSubtype,
                                 duration_ms=round(page.TransitionDuration*1000),
                                 forward=page.TransitionDirection))
            observations[name] = dict(sha256=digest(copy), pages=rows)
    return observations


def verify_transitions(folder, observations, readers):
    effects = ("cut fade wipe zoom flip push dissolve cover pull cut blinds checker circle "
               "comb diamond newsflash plus random randomBar split strips wedge wheel").split()
    assert set(observations) == {"transitions", "timed_push", "push"}
    differences = []
    for name, record in observations.items():
        filename = name+".pptx"
        assert record["sha256"] == digest(folder/filename)
        cases = [c for c in readers["cases"] if c["fixture"] == filename]
        assert len(cases) == (12 if name == "transitions" else 1)
        assert all(c["result"] == "passed" and c["sha256"] == record["sha256"]
                   and c["expected_corruption_detected"] for c in cases)
        pages = record["pages"]
        assert len(pages) == (len(effects) if name == "transitions" else 2)
        for i, page in enumerate(pages):
            if name == "transitions":
                effect, after, duration = effects[i], 3900 if i else 0, 725 if i else None
            elif i == 0:
                effect, after, duration = "cut", 4000 if name == "timed_push" else None, None
            else:
                effect, after, duration = "push", None, 1600
            assert isinstance(page["forward"], bool) and isinstance(page["subtype"], int)
            actual = page["after_ms"] if page["mode"] == 1 else None
            delta = {}
            if after != actual:
                delta["after_ms"] = [after, actual]
            if duration is not None and duration != page["duration_ms"]:
                delta["duration_ms"] = [duration, page["duration_ms"]]
            if (effect == "cut") != (page["kind"] == 0):
                delta["kind"] = [effect, page["kind"]]
            if delta:
                differences.append(dict(file=name, page=i+1, effect=effect, differences=delta))
    return dict(pages=sum(len(x["pages"]) for x in observations.values()),
                differences=differences, result="diverged" if differences else "matched_fields")



def observe_deck(check, doc, kind, stage, item):
    count = {"gradients": 6, "tiles": 6, "maps": 6, "formats": 6, "patterns": 58,
             "local_text": 4, "checks": 3 if stage == "-edited" else 2}.get(kind, 1)
    check.expect("slide count", doc.DrawPages.Count, count)
    if kind == "checks":
        item["pages"] = [record_page(check, doc, i) for i in range(count)]
    elif kind == "local_text":
        item["first"] = record_page(check, doc, 0)
    elif kind in ("bands", "media", "paint", "geometry"):
        check.step("read", slide=1)
        page = doc.DrawPages.getByIndex(0)
        check.expect("shape count", page.Count, 12 if kind == "paint" else 4)
        if kind == "paint":
            text = [["M"*10]]*2 + [["FIRST","LOWER"]]*4 + [["FIRST LOWER"],["FIRST"]]
            heights = [136,136,136,48] if stage == "-edited" else [50,80,50,48]
            item.update(text=[], heights=[])
            for i, wanted in enumerate(text, 4):
                check.step("read", slide=1, shape=i+1)
                shape = page.getByIndex(i)
                item["text"].append(shape.String.splitlines())
                check.expect("text", item["text"][-1], wanted)
                if i >= 8:
                    item["heights"].append(round(shape.Size.Height * 96 / 2540))
                    check.expect("height_px", item["heights"][-1], heights[i-8])
        elif kind == "media":
            item.update(objects=[], charts=[])
            for i in range(page.Count):
                check.step("read", slide=1, shape=i+1)
                shape = page.getByIndex(i)
                item["objects"].append(shape.ShapeType)
                if i >= 2:
                    data = shape.Model.Data
                    item["charts"].append(dict(series=data.getColumnDescriptions(),
                                               categories=data.getRowDescriptions(),
                                               values=data.getData()))
        else:
            check.step("table", slide=1, shape=4)
            shape = page.getByIndex(3)
            table = shape.Model
            if kind == "bands":
                item["bounds"] = [shape.Position.X,shape.Position.Y,shape.Size.Width,shape.Size.Height]
                item["widths"] = [table.Columns.getByIndex(c).Width for c in range(table.Columns.Count)]
                item["heights"] = [table.Rows.getByIndex(r).Height for r in range(table.Rows.Count)]
                item["grid"] = [[table.getCellByPosition(c,r).String for c in range(table.Columns.Count)]
                                for r in range(table.Rows.Count)]
            else:
                check.expect("columns", table.Columns.Count, 4)
                check.expect("rows", table.Rows.Count, 4)
                item["table_labels"] = []
                for r, c, wanted in ((0,0,"Merged"), (0,2,"Tall"), (2,0,"Wide"), (2,2,"End")):
                    check.step("table", slide=1, shape=4, row=r+1, column=c+1)
                    item["table_labels"].append(table.getCellByPosition(c,r).String)
                    check.expect("text", item["table_labels"][-1], wanted)
                check.step("group", slide=1, shape=1)
                group = page.getByIndex(0)
                check.expect("shape count", group.Count, 2)
                check.expect("shape count", group.getByIndex(0).Count, 2, child=1)
                item["group_bounds"] = [group.Position.X, group.Position.Y, group.Size.Width, group.Size.Height]


def observe(folder, directory, load, option, toolkit, version):
    import uno
    import office_observation
    # The oracle reads visible page content, independent of the PDF tag tree.
    filters = uno.Any("[]com.sun.star.beans.PropertyValue", (option("UseTaggedPDF", False),))
    output = folder / "impress-pages.json"
    report = dict(version=version, os=platform.platform(), result="incomplete", checks={},
                  reader_sha256=digest(folder/"evidence.json"), script_sha256=digest(Path(__file__)),
                  uno_sha256=digest(Path(__file__).with_name("check-writer-revisions-lo.py")))
    def save():
        output.write_text(json.dumps(report, indent=2), encoding="utf8")
    report["observation_sha256"] = office_observation.digest()
    check = office_observation.Observation(load, toolkit, report, save)
    save()
    report["sounds"] = observe_sounds(folder, directory, check, option, toolkit)
    report["transitions"] = observe_transitions(folder, directory, check, toolkit)
    save()
    decks = {"patterns":"patterns","schemes":"schemes","formats":"formats","maps":"maps","tiles":"tiles","gradients":"gradients","render-audit":"local_text","pages-standard":"checks","pages-portrait":"checks","nested-geometry":"geometry",
             "merged-bands":"bands","paint-limits":"paint","media-turns":"media"}
    for prefix, kind in decks.items():
        controls = dict(band_controls(folder/"merged-bands.pptx")) if kind == "bands" else {}
        stages = ("", "-edited") if kind in ("patterns", "schemes", "formats", "maps", "tiles", "gradients", "local_text") else ("", "-saved", "-edited")
        for name in [*(prefix + stage for stage in stages), *controls]:
            stage = name.removeprefix(prefix)
            copy = directory / (name + ".pptx")
            if name in controls:
                copy.write_bytes(controls[name])
            else:
                shutil.copyfile(folder / copy.name, copy)
            pdf = directory / (name + ".pdf")
            checks = report.setdefault(kind,{})
            item = checks[name] = dict(sha256=digest(copy))
            with check.open(copy, read_only=True) as doc:
                # Hidden opens still schedule editor layout on Windows. Avoid
                # running that layout during PDF export and document teardown.
                doc.CurrentController.Frame.LayoutManager.setVisible(False)
                observe_deck(check, doc, kind, stage, item)
                check.step("export", output=pdf.name)
                doc.storeToURL(pdf.as_uri(), (option("FilterName", "impress_pdf_Export"), option("FilterData", filters)))
                shutil.copyfile(pdf, folder/pdf.name)
                item["pdf_sha256"] = digest(pdf)
                toolkit.processEventsToIdle()
            if kind == "media" and stage:
                # Inspect each actual nested package in Calc. An Impress
                # series alone can be populated entirely from cached points.
                with ZipFile(copy) as archive:
                    for index, chart in enumerate(item["charts"], 1):
                        book = directory / f"{name}-{index}.xlsx"
                        book.write_bytes(archive.read(f"ppt/embeddings/chart{index}.xlsx"))
                        with check.open(book, read_only=True) as calc:
                            check.step("embedded", sheet="Data", cell="A1:B3", chart=index)
                            sheet = calc.Sheets.getByName("Data")
                            chart["worksheet"] = sheet.getCellRangeByName("A1:B3").getDataArray()
                            chart["workbook_sha256"] = digest(book)
            save()
    report["labels"] = observe_labels(folder, directory, check, toolkit, option)
    report["embedded"] = observe_embedded(folder, directory, check, toolkit)
    report["scatter"] = observe_scatter(folder, directory, check, toolkit, option)
    report["result"] = "collected"
    save()


def check_page_pixels(surface, name, title, check):
    """Compare PDF and native PNG exports in slide coordinates, regardless of DPI."""
    changed = name == "pages-portrait-edited"
    first = title == "Alpha"
    background = (252,250,242) if first else (224,239,250)
    if changed:
        background = {"Alpha": (218,243,218), "Beta": (224,239,250), "Copy": (253,240,206)}[title]
    def pixel(x, y, expected):
        check.at(x=x, y=y).expect("pixel RGB", surface.pixel(x,y)[:3], expected)

    pixel(4, 4, background)
    if "portrait" not in name:
        return
    # Outer reflection and 2x scale follow a 90-degree turn in child space.
    for x,y,color in [(440,770, (37,147,78) if not changed else background),
                      (440,810, (37,147,78) if changed else background),
                      (505,830, (113,57,187))]:
        expected = color if title == "Beta" else background
        pixel(x*surface.width//720, y*surface.height//960, expected)
    master, layout, alternate = (18,125,168), (205,101,59), (136,79,157)
    for x in (60,100,160,220,400):
        expected = background
        if title == "Copy":
            if 360 < x < 520:
                expected = alternate
        else:
            left = 80 if changed else 40
            if left < x < left+160:
                expected = master
            if title == "Beta" and 120 < x < 280:
                expected = layout
        pixel(x*surface.width//720, 640*surface.height//960, expected)


def font_run(span, requested):
    # Use the face on the text span. A PDF page can share unused font
    # resources with every other page in the deck.
    face = span["font"]
    assert face and requested
    return dict(text=span["text"], requested=requested, pdf_face=face)


def check_document(folder, name, item):
    import pymupdf
    size = (720,960) if "portrait" in name else (960,720)
    titles = ["Beta", "Copy", "Alpha"] if name.endswith("-edited") else ["Alpha", "Beta"]
    pdf = folder/(name+".pdf")
    source = Comparison(file=pdf.name, stage="pdf", sha256=item["pdf_sha256"])
    source.expect("sha256", digest(pdf), item["pdf_sha256"])
    deck = Comparison(file=name+".pptx", stage="shapes", sha256=item["sha256"])
    deck.expect("slide count", len(item["pages"]), len(titles))
    pages = []
    with pymupdf.open(pdf) as doc:
        source.expect("pages", len(doc), len(titles))
        for page, seen, title in zip(doc, item["pages"], titles, strict=True):
            sheet = source.at(page=page.number+1, title=title)
            slide = deck.at(slide=page.number+1, title=title)
            first = title == "Alpha"
            slide.expect("notes", seen["notes"], ("Alpha" if first else "Beta") + " notes\nSecond line")
            slide.expect("size_px", [n*96/2540 for n in seen["size"]], size, axes=("component",), tolerance=.1)
            sheet.expect("width_pt", page.rect.width, size[0]*.75, tolerance=.1)
            sheet.expect("height_pt", page.rect.height, size[1]*.75, tolerance=.1)
            changed = name == "pages-portrait-edited"
            check_page_pixels(page.get_pixmap(), name, title, sheet)
            spans = [s for block in page.get_text("dict")["blocks"] for line in block.get("lines",[]) for s in line["spans"]]
            expected = [("Alpha", (90 if changed else 70,50,550,90), "Georgia", 36, True, False, 0x1E7145 if changed else 0x336699)] if first else [
                (title,(110,65,530,90), "Georgia", 24, False, False, 0xA02050),
                ("Detail",(80,220,520,200), "Calibri", 21 if changed and title == "Beta" else 17, True, True, 0)]
            slide.expect("shapes", len(seen["shapes"]), len(expected))
            sheet.expect("text spans", len(spans), len(expected))
            runs = []
            pages.append(runs)
            for index, (shape, span, values) in enumerate(zip(seen["shapes"], spans, expected, strict=True), 1):
                text, bounds, family, points, bold, italic, color = values
                obj = slide.at(shape=index)
                run = sheet.at(span=index, bounds_pt=span["bbox"], font=span["font"])
                for field, wanted in dict(text=text, font=family, points=points, bold=bold, italic=italic).items():
                    obj.expect(field, shape[field], wanted)
                obj.expect("bounds_px", [n*96/2540 for n in shape["bounds"]], bounds,
                           axes=("component",), tolerance=.1)
                if text != "Detail" or shape["color"] != -1:
                    obj.expect("color", shape["color"], color)
                run.text(span["text"], text)
                run.expect("color", span["color"], color)
                run.expect("points", span["size"], points, tolerance=.15)
                runs.append(font_run(span, shape["font"]))
                # Check alignment in rendered page coordinates, allowing font substitution.
                x,y,w,h = bounds
                left,top,right,bottom = (n / .75 for n in span["bbox"])
                if not (x <= left < right <= x+w and y <= top < bottom <= y+h):
                    run.expect("containment_px", [left,top,right,bottom], {"inside":[x,y,x+w,y+h]})
                if text=="Detail":
                    run.expect("right gap_px", x+w-right, 0, tolerance=20)
                    run.expect("bottom gap_px", y+h-bottom, 0, tolerance=20)
                else:
                    run.expect("center_px", (left+right)/2, x+w/2, tolerance=15)
    return pages


def check_negative_controls(folder, observed):
    # Change one collected value at a time. The PDF bytes and hashes remain
    # valid, so stale or partial UNO observations must fail semantic checks.
    name = "pages-portrait-edited"
    controls = {
        "missing-page": lambda pages: pages.pop(),
        "wrong-order": lambda pages: pages.reverse(),
        "wrong-notes": lambda pages: pages[1].update(notes=pages[2]["notes"]),
        "wrong-font": lambda pages: pages[2]["shapes"][0].update(points=18),
        "wrong-geometry": lambda pages: pages[1]["shapes"][1].update(bounds=[0]*4),
        "wrong-color": lambda pages: pages[0]["shapes"][0].update(color=0),
    }
    for label, change in controls.items():
        item = deepcopy(observed[name])
        change(item["pages"])
        try:
            check_document(folder, name, item)
        except Difference:
            continue
        raise AssertionError(f"Undetected change: {label}")
    return list(controls)


def verify_bands(folder, observations, readers):
    """Separate row loss from column collapse and check the rendered text."""
    import pymupdf
    import geometry_cases
    prefix = "merged-bands"
    source = folder / (prefix + ".pptx")
    assert digest(source) == digest(Path(geometry_cases.__file__).parent/"fixtures"/source.name)
    cases = {Path(c["fixture"]).stem:c for c in readers["cases"] if c["check"] == "bands"}
    assert cases.keys() == {prefix+"-saved", prefix+"-edited"}
    controls = dict(band_controls(source))
    assert observations.keys() == {prefix, *cases, *controls}
    labels = ["Merged","Tall","Wide","End"]
    grid = [["Merged","","Tall"],["","",""],["Wide","","End"]]
    result = {}

    def near(actual, expected):
        return len(actual) == len(expected) and all(abs(n*96/2540-px) < 1 for n,px in zip(actual,expected))

    for name, item in observations.items():
        edited = name == prefix+"-edited"
        if name in controls:
            assert item["sha256"] == hashlib.sha256(controls[name]).hexdigest(), name
        else:
            deck = folder / (name+".pptx")
            assert item["sha256"] == digest(deck)
            if name != prefix:
                case = cases[name]
                assert case["result"] == "passed" and case["expected_corruption_detected"]
                assert case["sha256"] == item["sha256"] and case["source_sha256"] == digest(source)
            geometry_cases.check_package(deck, edited, bands=True)
        pdf = folder / (name+".pdf")
        assert digest(pdf) == item["pdf_sha256"]
        with pymupdf.open(pdf) as doc:
            assert len(doc) == 1
            words = [w[4] for w in doc[0].get_text("words")]
        widths = [160,200,240] if edited else [160,260,180]
        heights = [50,40,90] if edited else [50,70,60]
        frame = near(item["bounds"], [120,480,600,180])
        if item["grid"] == grid:
            assert frame and words == labels and near(item["widths"], widths) and near(item["heights"], heights), name
            outcome = "matched"
        elif name == prefix+"-open-row":
            assert frame and words == labels and item["grid"] == [[r[0],r[2]] for r in grid], name
            assert near(item["widths"], [420,180]) and near(item["heights"], heights)
            outcome = "collapsed-column"
        else:
            assert name != prefix+"-open-both" and item["grid"] == grid[:2] and words == labels[:2], name
            assert item["bounds"] == [0,0,100,100] and near(item["widths"], widths), name
            assert near(item["heights"], [sum(heights[:2]), heights[-1]]), name
            outcome = "lost-row"
        result[name] = dict(words=words, outcome=outcome, **{k:item[k] for k in ("grid","bounds","widths","heights")})
    assert result[prefix+"-saved"] == result[prefix]
    assert result[prefix+"-edited"]["outcome"] == result[prefix]["outcome"]
    passed = all(item["outcome"] == "matched" for item in result.values())
    return dict(result="matched" if passed else "diverged", expected_grid=grid, observations=result)


def verify_charts(folder, name, charts):
    """Compare Impress chart objects to both the fixture and Calc's own observations."""
    source = Comparison(file=name+".pptx", stage="chart", slide=1)
    source.expect("chart count", len(charts), 2)
    with ZipFile(folder/(name+".pptx")) as deck:
        for index, chart in enumerate(charts, 1):
            check = source.at(chart=index, shape=index+2)
            check.expect("series", chart["series"], ["Sales"], axes=("series",))
            check.expect("categories", chart["categories"], ["A", "B"], axes=("point",))
            check.expect("values", chart["values"], [[1], [6]], axes=("point", "series"))
            if name != "media-turns":
                part = f"ppt/embeddings/chart{index}.xlsx"
                book = check.at(part=part, sheet="Data")
                book.expect("workbook_sha256", chart["workbook_sha256"], hashlib.sha256(deck.read(part)).hexdigest())
                book.expect("worksheet", chart["worksheet"], [["", "Sales"], ["A", 1], ["B", 6]],
                            axes=("row", "column"))
    return charts


def pattern_patches(path):
    """The 67 tile probes can fall between every thin stroke in Impress."""
    import pymupdf
    patches = []
    with pymupdf.open(path) as pdf:
        for number, page in enumerate(pdf, 1):
            pix = page.get_pixmap(matrix=pymupdf.Matrix(4, 4),
                                  clip=pymupdf.Rect(20, 20, 92, 92))
            if pix.is_unicolor:
                # Impress 26.8 only paints the blue base on these two fallback cases.
                check = Comparison(file=path.name, stage="pixels", page=number, clip_pt=[20,20,92,92])
                check.expect("solid fill", True, number in (55, 56))
                check.expect("RGB", pix.pixel(0,0), (0,0,255))
            patches.append(dict(sha256=hashlib.sha256(pix.samples).hexdigest(),
                                solid=pix.is_unicolor))
    return patches


def verify_background(folder, case, samples):
    assert set(samples) == {case.stem, case.stem+"-edited"}
    draws = {}
    for name, entry in samples.items():
        pdf = folder/(name+".pdf")
        assert digest(pdf) == entry["pdf_sha256"] and digest(folder/(name+".pptx")) == entry["sha256"]
        draws[name] = case.pixels(pdf.read_bytes(), original=name == case.stem)
    original, edited = draws[case.stem], draws[case.stem+"-edited"]
    check = Comparison(file=case.stem+"-edited.pdf", stage="pixels")
    def verify_colors(samples, original=False):
        errors = case.differences(samples, original)
        if errors:
            first = errors[0]
            name = case.stem + (".pdf" if original else "-edited.pdf")
            check.at(file=name, page=first["slide"], point_96dpi=first["point"]).expect(
                "RGB", first["actual"], first["expected"])

    if case.stem == "patterns":
        check.expect("RGB", edited, original, axes=("page","point"))
        patches = pattern_patches(folder/"patterns.pdf")
        check.at(file="patterns.pdf").expect("patches", len(patches), len(case.probes))
        check.at(clip_pt=[20,20,92,92]).expect("patch", pattern_patches(folder/"patterns-edited.pdf"),
                                                patches, axes=("page",))
        return dict(samples=original, patches=patches)
    if case.stem == "schemes":
        verify_colors(original, original=True)
        verify_colors(edited)
        return edited
    if case.stem == "formats":
        # The original 2048px SVG renders at a different scale in Impress.
        # Its converted PNG must satisfy the independent physical-period oracle.
        verify_colors(edited)
    for page, (before, after) in enumerate(zip(original, edited, strict=True), 1):
        if case.stem == "formats" and page >= 4:
            # Impress 26.8 fills the original large SVG with its upper-left
            # quadrant. Keep that source divergence visible in the report.
            if page == 6 and before == [[255,0,0]] * len(before):
                continue
            # The SVG is vector in the source PDF, raster in the exported one.
            # Its saturated channels can differ by one quantization step.
            check.at(page=page).expect("RGB", after, before, axes=("point","channel"), tolerance=2)
        else:
            if len(set(map(tuple, before))) < 2:
                check.at(file=case.stem+".pdf", page=page).expect("colors", before, {"minimum distinct":2})
            check.at(page=page).expect("RGB", after, before, axes=("point",))
    return draws[case.stem]


def verify_map_text(folder, case):
    original, edited = [case.text_colors((folder/name).read_bytes())
                        for name in ("maps.pdf", "maps-edited.pdf")]
    Comparison(file="maps-edited.pdf", stage="text").expect("RGB", edited, original, axes=("page",))
    return original


def verify_local_text(folder, samples):
    import pymupdf
    assert set(samples) == {"render-audit", "render-audit-edited"}
    original = samples["render-audit"]["first"]
    edited = samples["render-audit-edited"]["first"]
    deck = Comparison(file="render-audit-edited.pptx", stage="shapes", slide=1)
    deck.expect("notes", edited["notes"], "页内文字样式 — local text defaults")
    deck.expect("size", edited["size"], original["size"])
    deck.expect("shapes", len(edited["shapes"]), len(original["shapes"]))
    for i, (a, b) in enumerate(zip(original["shapes"], edited["shapes"]), 1):
        for key in ("font", "bold", "italic", "points", "color", "text"):
            deck.at(shape=i).expect(key, b[key], a[key])
    rendered = {}
    fonts = {}
    for name, item in samples.items():
        pdf = folder/(name+".pdf")
        assert digest(pdf) == item["pdf_sha256"] and digest(folder/(name+".pptx")) == item["sha256"]
        check = Comparison(file=pdf.name, stage="pdf", sha256=item["pdf_sha256"])
        with pymupdf.open(pdf) as doc:
            check.expect("pages", len(doc), 4)
            spans = [s for block in doc[0].get_text("dict")["blocks"]
                     for line in block.get("lines", []) for s in line["spans"]]
            text = "".join(s["text"] for s in spans)
            if "Typography" not in text:
                check.at(page=1).expect("text", text, {"contains":"Typography"})
            slide = Comparison(file=name+".pptx", stage="shapes", slide=1)
            slide.expect("shapes", len(item["first"]["shapes"]), 4)
            for i, shape in enumerate(item["first"]["shapes"], 1):
                slide.at(shape=i).expect("font", shape["font"], "Microsoft YaHei")
            fonts[name] = [font_run(s, "Microsoft YaHei") for s in spans]
            rendered[name] = [(s["text"], s["font"], s["color"], round(s["size"], 1)) for s in spans]
    check = Comparison(file="render-audit-edited.pdf", stage="pdf", page=1)
    reference, changed = rendered["render-audit"], rendered["render-audit-edited"]
    check.expect("text spans", len(changed), len(reference))
    for index, (before, after) in enumerate(zip(reference, changed), 1):
        run = check.at(span=index)
        run.text(after[0], before[0])
        for key, expected, actual in zip(("font","color","points"), before[1:], after[1:], strict=True):
            run.expect(key, actual, expected)
    return dict(spans=len(rendered["render-audit"]), shapes=len(original["shapes"]), fonts=fonts)


def read_observations(folder):
    source = folder / "impress-pages.json"
    observed = json.loads(source.read_text(encoding="utf8"))
    assert observed["version"] and observed["result"] == "collected"
    assert observed["script_sha256"] == digest(Path(__file__))
    assert observed["observation_sha256"] == digest(Path(__file__).with_name("office_observation.py"))
    assert observed["uno_sha256"] == digest(Path(__file__).with_name("check-writer-revisions-lo.py"))
    assert observed["reader_sha256"] == digest(folder/"evidence.json")
    readers = json.loads((folder/"evidence.json").read_text(encoding="utf8"))
    root = Path(__file__).resolve().parents[2]
    assert readers["result"] == "passed"
    assert readers["manifest_sha256"] == digest(root/"tests/office/capabilities.json")
    assert readers["script_sha256"] == digest(root/"crates/export/tests/verify_office_readers.py")
    return observed, readers


def verify(folder):
    observed, readers = read_observations(folder)
    root = Path(__file__).resolve().parents[2]
    cases = json.loads((root/"tests/office/capabilities.json").read_text(encoding="utf8"))
    expected = {c["id"]:c for c in cases if c["check"]=="pages"}
    links = {}
    for entry in readers["cases"]:
        if entry["check"] != "pages":
            continue
        case = expected.pop(entry["id"])
        assert entry["result"] == "passed" and entry["expected_corruption_detected"]
        for field, key in [("fixture","sha256"),("source","source_sha256")]:
            filename = case[field]
            name = Path(filename).stem
            assert filename == entry[field] and digest(folder/filename) == entry[key] == observed["checks"][name]["sha256"]
            if field == "source":
                assert entry[key] == digest(root/"crates/export/tests/fixtures"/filename)
            links.setdefault(name, []).append(entry["id"])
    assert not expected and set(links) == set(observed["checks"]) and len(links)==6
    fonts = {name: check_document(folder, name, item) for name, item in observed["checks"].items()}
    sys.path.insert(0, str(root/"crates/export/tests"))
    import geometry_cases
    assert readers["geometry_validator_sha256"] == digest(Path(geometry_cases.__file__))
    geometry = geometry_cases.verify_folder(folder, False)
    assert set(geometry) == set(observed["geometry"])
    for name, entry in geometry.items():
        seen = observed["geometry"][name]
        assert seen["sha256"] == entry["sha256"] and seen["pdf_sha256"] == entry["pdf"]["sha256"]
        assert seen["table_labels"] == ["Merged","Tall","Wide","End"]
        expected = [310 if name.endswith("-edited") else 250, 90, 300, 310]
        assert all(abs(n*96/2540-px)<1 for n,px in zip(seen["group_bounds"],expected,strict=True))
    import paint_cases, media_cases, scatter_cases, embedded_cases, label_cases
    labels = label_cases.verify_impress(folder,observed["labels"],readers,digest)
    embedded = embedded_cases.verify_observations(folder, observed["embedded"], readers, digest)
    assert readers["scatter_validator_sha256"] == digest(Path(scatter_cases.__file__))
    scatter = scatter_cases.verify_observations(folder, observed["scatter"], digest)
    sys.path.insert(0, str(root/"tests/office"))
    import scatter_pixels
    for file, item in scatter.items():
        pdf = folder / (file + ".pdf")
        assert digest(pdf) == item["pdf_sha256"]
        points = scatter_pixels.scatter_pixels(pdf.read_bytes(), True)
        scatter_pixels.check_positions(points, file, 4 if "-edited" in file else 10)
    for ext in ("xlsx","pptx"):
        name = "scatter-axes." + ext
        assert scatter[name]["sha256"] == digest(root/"crates/export/tests/fixtures"/name)
        entries = [c for c in readers["cases"] if c["check"] == "scatter" and c["source"] == name]
        assert len(entries) == 6
        for c in entries:
            assert c["result"] == "passed" and c["expected_corruption_detected"]
            assert c["sha256"] == scatter[c["fixture"]]["sha256"]
            assert c["source_sha256"] == scatter[name]["sha256"]
    def check_visual(kind, module):
        assert readers[kind+"_validator_sha256"] == digest(Path(module.__file__))
        values=module.verify_folder(folder, False)
        assert set(values) == set(observed[kind])
        for name, entry in values.items():
            seen = observed[kind][name]
            assert seen["sha256"] == entry["sha256"] and seen["pdf_sha256"] == entry["pdf"]["sha256"]
        return values
    import background_cases
    backgrounds = {key: verify_background(folder, case, observed[key])
                   for key,case in background_cases.CASES.items()}
    local_text = verify_local_text(folder, observed["local_text"])
    paint=check_visual("paint",paint_cases)
    media=check_visual("media",media_cases)
    for name, entry in media.items():
        entry["charts"] = verify_charts(folder, name, observed["media"][name]["charts"])
    controls = check_negative_controls(folder, observed["checks"])
    sounds = verify_sounds(folder, observed["sounds"], readers)
    transitions = verify_transitions(folder, observed["transitions"], readers)
    return dict(result="passed", version=observed["version"], fonts=fonts, capabilities=links, transitions=transitions, sounds=sounds,
                scatter_script_sha256=digest(Path(scatter_pixels.__file__)),
                **backgrounds, maps_text=verify_map_text(folder, background_cases.CASES["maps"]), local_text=local_text, geometry=geometry, paint=paint, media=media, scatter=scatter, embedded=embedded, labels=labels, bands=verify_bands(folder,observed["bands"],readers),
                negative_controls=controls, observations_sha256=digest(folder/"impress-pages.json"))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    if sys.argv[1] == "--powerpoint-png":
        import pymupdf
        _, _, png, deck, title = sys.argv
        check_page_pixels(pymupdf.Pixmap(png), Path(deck).stem, title,
                          Comparison(file=Path(png).name, stage="png", title=title))
        sys.exit(0)
    folder = Path(sys.argv[1])
    result = folder / "page-evidence.json"
    report = {}
    with comparison_report(result, report):
        report.update(verify(folder))
    print("Verified Impress geometry, inherited text and multilingual text boxes after a notes edit")
    print("Impress transition metadata:", report["transitions"]["result"], len(report["transitions"]["differences"]), "pages differ")
    print("Separate merged-band comparison:", report["bands"]["result"])
    print("Video poster and chart differences:", {n:v["pdf"]["differences"] for n,v in report["media"].items()})
    print("Picture alpha and overflow differences:", {n:v["pdf"]["differences"] for n,v in report["paint"].items()})
