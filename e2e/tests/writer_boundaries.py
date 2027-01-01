"""Measure paragraph-break redlines with and without range comments in Writer."""
import json
import platform
import runpy
import shutil
from writer_downloads import note_stories, ObservedDocument
from pathlib import Path
from writer_review import compare, sha, snapshot, ranges


def note_anchor(note):
    anchor = note.Anchor
    left = anchor.Text.createTextCursorByRange(anchor.Start)
    right = anchor.Text.createTextCursorByRange(anchor.End)
    assert left.goLeft(1, True) and right.goRight(1, True)
    return dict(text=note.String.strip(), before=left.String, after=right.String)


def read(doc):
    result = snapshot(doc)
    result["tree"] = [[kind, text.replace("\r\n", "\n")] for kind, text in result["tree"]]
    for mark in result["changes"]:
        mark[2] = mark[2].replace("\r\n", "\n")
    fields = doc.TextFields.createEnumeration()
    comments = {}
    while fields.hasMoreElements():
        field = fields.nextElement()
        if field.supportsService("com.sun.star.text.TextField.Annotation"):
            assert field.Content not in comments
            comments[field.Content] = [field.Author, field.Anchor.String.replace("\r\n", "\n")]
    result["comments"] = comments
    return result


def observe(path, directory, load, option, toolkit, dispatcher, version, *, group=None):
    pagination = json.loads((Path(__file__).resolve().parents[2]/"tests/office/writer-pagination.json").read_bytes())
    parallel = {stem for stem in pagination if stem.startswith("parallel")}
    if group is not None and group != "main" and group not in parallel:
        raise ValueError(f"Unknown Writer group: {group}")
    output = path / ("boundaries-evidence.json" if group is None else f"boundaries-{group}.json")
    output.unlink(missing_ok=True)
    report = dict(version=version, os=platform.platform(), observer_sha256=sha(Path(__file__)),
                  driver_sha256=sha(Path(__file__).with_name("writer_downloads.py")),
                  snapshot_sha256=sha(Path(__file__).with_name("writer_review.py")),
                  runner_sha256=sha(Path(__file__).with_name("check-writer-revisions-lo.py")), cases={})
    if group is None or group == "main":
        revisions(path, directory, load, option, toolkit, dispatcher, output, report)
        groups = {kind: ("writer-"+kind, kind+"-edited") for kind in ("grid","pictures","anchors","columns","citations")}
        groups["pagination"] = [name for name in pagination if group is None or name not in parallel]
    else:
        groups = {"pagination": [group]}
    print_documents(path, directory, load, option, groups, output, report)
    output.write_text(json.dumps(report, indent=2), encoding="utf8")


def revisions(path, directory, load, option, toolkit, dispatcher, output, report):
    generator = runpy.run_path(str(Path(__file__).with_name("writer-revision-docx.py")))
    (path / "boundaries-control.docx").write_bytes(generator["boundaries"](comments=False))
    families = ("boundaries", "transitions", "edges")
    modes = ("source", "saved", "partial", "accepted", "rejected")
    cases = [("boundaries","control"), *((family, mode) for family in families for mode in modes)]
    for family, mode in cases:
        name = f"review-{family}.docx" if mode == "source" else f"{family}-{mode}.docx"
        source = directory / name
        shutil.copyfile(path / name, source)
        case = dict(sha256=sha(source), outcomes={})
        report["cases"].setdefault(family, {})[mode] = case
        actions = ["Accept", "Reject"] if mode in ("source", "control", "saved") else ["Open"]
        if mode == "source" and family != "edges":
            actions.append("Individual")
        for action in actions:
            with ObservedDocument(output, source, load, family=family, action=action) as (doc, step):
                before = read(doc)
                compare(case.setdefault("before", before), before, file=source.name,
                        action=action, stage="repeat-open", step=step)
                if action == "Open":
                    continue
                if action == "Individual":
                    deleted = [cursor for m, cursor in ranges(doc) if m.RedlineType == "Delete"]
                    assert len(deleted) == (3 if family == "boundaries" else 2)
                    doc.CurrentController.select(deleted[-1 if family == "boundaries" else 0])
                    command = ".uno:AcceptTrackedChange"
                else:
                    command = f".uno:{action}AllTrackedChanges"
                step("dispatch", command=command, redlines=doc.Redlines.Count)
                dispatcher.executeDispatch(doc.CurrentController.Frame, command, "", 0, ())
                toolkit.processEventsToIdle()
                saved = directory / f"lo-{family}-{mode}-{action}.docx"
                step("save", target=saved.name)
                doc.storeAsURL(saved.as_uri(), (option("FilterName", "Office Open XML Text"),))
            with ObservedDocument(output, saved, load, family=family, action=action) as (reopened, step):
                step("reopen", source=name)
                outcome = read(reopened)
                outcome["sha256"] = sha(saved)
                case["outcomes"][action] = outcome
                shutil.copyfile(saved, path / saved.name)
                print(family, mode, action, len(before["changes"]), len(outcome["changes"]), outcome["tree"], flush=True)


def print_documents(path, directory, load, option, groups, output, report):
    for family, stems in groups.items():
        report[family] = {}
        for stem in stems:
            source = directory / (stem + ".docx")
            shutil.copyfile(path / source.name, source)
            with ObservedDocument(output, source, load, family=family) as (doc, step):
                pdf = directory / (stem + ("-lo.pdf" if family == "pagination" else ".pdf"))
                settings = [option("FilterName", "writer_pdf_Export")]
                if stem in ("folios", "folios-edited"):
                    # LibreOffice normally omits automatic parity pages from PDF.
                    import uno
                    data = uno.Any("[]com.sun.star.beans.PropertyValue", (option("IsSkipEmptyPages", False),))
                    settings.append(option("FilterData", data))
                if stem.startswith("note-grid"):
                    stories = note_stories(doc, step)
                    assert stories, stem
                step("print")
                doc.storeToURL(pdf.as_uri(), tuple(settings))
                shutil.copyfile(pdf, path / pdf.name)
                step("objects")
                report[family][stem] = dict(sha256=sha(source), pdf_sha256=sha(pdf),
                                            tables=doc.TextTables.Count, pictures=doc.GraphicObjects.Count)
                if stem.startswith("note-grid"):
                    report[family][stem]["notes"] = stories
                if stem in ("mixed", "mixed-edited"):
                    fonts = report[family][stem]["fonts"] = {}
                    search = doc.createSearchDescriptor()
                    search.SearchCaseSensitive = True
                    for text in ("Tall06", "Wide17", "Last03"):
                        step("font", text=text)
                        search.SearchString = text
                        matches = doc.findAll(search)
                        assert matches.Count == 1, (stem, text)
                        hit = matches.getByIndex(0)
                        assert hit.String == text
                        fonts[text] = dict(face=hit.CharFontName, points=hit.CharHeight)
                if family == "citations":
                    for key, notes in (("footnotes", doc.Footnotes), ("endnotes", doc.Endnotes)):
                        anchors = report[family][stem][key] = []
                        for i in range(notes.Count):
                            step("anchor", story=key, index=i+1)
                            anchors.append(note_anchor(notes.getByIndex(i)))
