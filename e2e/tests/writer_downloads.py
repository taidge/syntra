"""Open isolated browser downloads and retain the first failed Writer operation."""
import json
import os
from pathlib import Path
import shutil
import time
import traceback

from writer_review import sha


def on_bridge_disposed(callback):
    import uno
    import unohelper
    from com.sun.star.lang import XEventListener

    class Listener(unohelper.Base, XEventListener):
        def disposing(self, event):
            callback(time.monotonic_ns())

    local = uno.getComponentContext()
    factory = local.ServiceManager.createInstanceWithContext("com.sun.star.bridge.BridgeFactory", local)
    bridge, = factory.getExistingBridges()
    bridge.addEventListener(Listener())


class ObservedDocument:
    """Keep PyUNO exceptions intact. contextmanager assigns __traceback__
    on exit, which PyUNO tries to convert to a UNO property value.
    """
    def __init__(self, output, source, load, *, action="Open", family=None, copy=None, results=None):
        self.output, self.source, self.load, self.copy = output, source, load, copy
        self.position = dict(file=source.name, action=action)
        if family:
            self.position["family"] = family
        self.evidence = {} if results is None else results
        self.doc = None

    def save(self, status):
        record = dict(self.evidence, result=status, position=self.position)
        self.output.write_text(json.dumps(record, ensure_ascii=False, indent=2), encoding="utf8")

    def step(self, stage, **location):
        self.position.update(stage=stage, location=location)
        self.save("running")

    def failure(self, error):
        self.evidence["error"] = "".join(traceback.format_exception(error))
        self.save("failed")
        if self.doc is not None:
            try:
                self.doc.close(True)
            except Exception:
                self.evidence["cleanup_error"] = traceback.format_exc()
                self.save("failed")

    def __enter__(self):
        try:
            if self.copy is not None:
                self.step("copy")
                shutil.copyfile(self.source, self.copy)
                self.source = self.copy
            self.position["sha256"] = sha(self.source)
            self.step("open")
            self.doc = self.load(self.source)
            self.step("read")
            return self.doc, self.step
        except Exception as exc:
            self.failure(exc)
            raise

    def __exit__(self, kind, error, tb):
        if error is not None:
            self.failure(error)
            return
        try:
            self.step("close")
            closing, self.doc = self.doc, None
            closing.close(True)
        except Exception as exc:
            self.failure(exc)
            raise


def note_stories(doc, step):
    """UNO note enumerations may expose only a placeholder for a table."""
    def paragraphs(text, owner, path):
        result = []
        step("notes", **owner, path=path, operation="enumerate")
        items = text.createEnumeration()
        while items.hasMoreElements():
            block = [*path, len(result) + 1]
            step("notes", **owner, path=block, operation="block")
            node = items.nextElement()
            if node.supportsService("com.sun.star.text.TextTable"):
                result.append(cells(node, owner, block))
            else:
                result.append(node.String)
        return result

    def cells(table, owner, path):
        result = {}
        step("notes", **owner, path=path, operation="addresses")
        for address in table.getCellNames():
            cell = [*path, address]
            step("notes", **owner, path=cell, operation="cell")
            result[address] = paragraphs(table.getCellByName(address), owner, cell)
        return result

    def story(notes, owner):
        step("notes", **owner, operation="lookup")
        note = notes.getByIndex(owner["index"] - 1)
        step("notes", **owner, operation="anchor")
        anchor = note.Anchor
        left = anchor.Text.createTextCursorByRange(anchor.Start)
        right = anchor.Text.createTextCursorByRange(anchor.End)
        before = left.String if left.goLeft(1, True) else ""
        after = right.String if right.goRight(1, True) else ""
        blocks = paragraphs(note, owner, [])
        return dict(before=before, after=after, paragraphs=[s for s in blocks if isinstance(s, str) and s.strip()])

    result = {}
    for kind in ("Footnotes", "Endnotes"):
        step("notes", story=kind, operation="count")
        notes = getattr(doc, kind)
        result[kind.lower()] = [story(notes, dict(story=kind, index=i+1)) for i in range(notes.Count)]
    if not any(result.values()):
        return None
    # Read the cell trees independently from the document's table collection.
    step("notes", story="TextTables", operation="count")
    tables = doc.TextTables
    result["tables"] = []
    for i in range(tables.Count):
        owner = dict(story="TextTables", index=i+1)
        step("notes", **owner, operation="lookup")
        result["tables"].append(cells(tables.getByIndex(i), owner, []))
    return result


def observe_downloads(path, directory, load, option, version, sample, observer, measure, actions=lambda _: (None,)):
    output = path / f"writer-{sample}.json"
    if trace := os.environ.get("SYNTRA_UNO_LIFECYCLE"):
        def closed(ticks):
            record = dict(sample=sample, disposed_ns=ticks, pid=os.getpid())
            Path(trace).with_suffix(".bridge.json").write_text(json.dumps(record), encoding="utf8")
        on_bridge_disposed(closed)
    result = dict(version=version, observer_sha256=sha(Path(observer)), driver_sha256=sha(Path(__file__)),
                  pid=os.getpid(),
                  runner_sha256=sha(Path(__file__).with_name("check-writer-revisions-lo.py")),
                  snapshot_sha256=sha(Path(__file__).with_name("writer_review.py")), cases={})
    def save(status):
        output.write_text(json.dumps(dict(result, result=status, position={}),
                                     ensure_ascii=False, indent=2), encoding="utf8")

    save("running")
    for file in sorted(path.glob("*.docx")):
        local = directory / file.name
        for action in actions(file):
            name = f"{file.stem}-{action}" if action else file.stem
            with ObservedDocument(output, file, load, copy=local, action=action or "Open", results=result) as (doc, step):
                data = measure(doc, action, step)
                stories = note_stories(doc, step)
                if stories is not None:
                    data["notes"] = stories
                step("print")
                pdf = directory / (name + ".pdf")
                doc.storeToURL(pdf.as_uri(), (option("FilterName", "writer_pdf_Export"),))
                shutil.copyfile(pdf, path / pdf.name)
                data.update(sha256=sha(local), pdf_sha256=sha(pdf))
            result["cases"][name] = data
    save("passed")
