"""Collect Writer's actual redlines and reopened paragraph trees via UNO."""
import hashlib
import json
from pathlib import Path
import platform
import shutil


def sha(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def compare(expected, observed, *, file, action, stage, step=None):
    """Locate the first unequal leaf without normalizing types or text."""
    absent = object()

    def visit(want, got, path):
        if isinstance(want, dict) and isinstance(got, dict):
            for key in dict.fromkeys([*want, *got]):
                visit(want.get(key, absent), got.get(key, absent), [*path, key])
            return
        if isinstance(want, list) and isinstance(got, list):
            for i in range(max(len(want), len(got))):
                visit(want[i] if i < len(want) else absent, got[i] if i < len(got) else absent, [*path, i])
            return
        if type(want) is type(got) and want == got:
            return
        missing = {"missing": True}
        location = dict(path=path, expected=missing if want is absent else want,
                        actual=missing if got is absent else got)
        if len(path) >= 2 and path[0] == "tree" and path[1] < len(expected["tree"]):
            location["block"] = expected["tree"][path[1]][0]
        fields = {"changes": ["kind", "author", "text", "date"],
                  "tree": ["block", "text"], "comments": ["author", "anchor"]}
        if len(path) >= 3 and path[0] in fields and type(path[2]) is int and path[2] < len(fields[path[0]]):
            location["field"] = fields[path[0]][path[2]]
        if step:
            step(stage, **location)
        raise AssertionError(dict(file=file, action=action, stage=stage, **location))

    visit(expected, observed, [])


def ranges(doc):
    for i in range(doc.Redlines.Count):
        mark = doc.Redlines.getByIndex(i)
        start = mark.RedlineStart
        cursor = start.Text.createTextCursorByRange(start)
        cursor.gotoRange(mark.RedlineEnd, True)
        yield mark, cursor


def snapshot(doc):
    changes = []
    for mark, cursor in ranges(doc):
        date = mark.RedlineDateTime
        changes.append([mark.RedlineType, mark.RedlineAuthor, cursor.String,
                        [date.Year, date.Month, date.Day, date.Hours, date.Minutes, date.Seconds]])
    blocks = doc.Text.createEnumeration()
    tree = []
    while blocks.hasMoreElements():
        node = blocks.nextElement()
        if node.supportsService("com.sun.star.text.TextTable"):
            for address in node.getCellNames():
                tree.append([address, node.getCellByName(address).String])
        elif node.NumberingStyleName:
            tree.append([f"list {node.NumberingLevel}", node.String])
        else:
            tree.append(["body", node.String])
    return dict(changes=changes, tree=tree)


def observe(path, directory, load, option, toolkit, dispatcher, version):
    from writer_downloads import ObservedDocument
    report = dict(version=version, os=platform.platform(), observer_sha256=sha(Path(__file__)),
                  driver_sha256=sha(Path(__file__).with_name("writer_downloads.py")),
                  runner_sha256=sha(Path(__file__).with_name("check-writer-revisions-lo.py")), cases={})
    evidence = path / "writer-evidence.json"
    evidence.unlink(missing_ok=True)

    def dispatch(action):
        step("dispatch", command=action, redlines=doc.Redlines.Count)
        dispatcher.executeDispatch(doc.CurrentController.Frame, ".uno:" + action, "", 0, ())
        toolkit.processEventsToIdle()

    for mode in ("mixed", "saved", "partial", "accepted", "rejected"):
        source = path / f"review-{mode}.docx"
        staged = directory / source.name
        shutil.copyfile(source, staged)
        case = dict(sha256=sha(staged), outcomes={})
        report["cases"][mode] = case
        operations = ["Accept", "Reject"] if mode not in ("accepted", "rejected") else ["Open"]
        if mode == "mixed":
            operations.append("Individual")
        for action in operations:
            with ObservedDocument(evidence, staged, load, family=mode, action=action) as (doc, step):
                before = snapshot(doc)
                compare(case.setdefault("before", before), before, file=source.name,
                        action=action, stage="repeat-open", step=step)
                if action == "Open":
                    continue
                if action == "Individual":
                    for token, decision in [("+", "Reject"), ("!", "Accept")]:
                        step("select", token=token, decision=decision)
                        (target,) = [cursor for _, cursor in ranges(doc) if cursor.String == token]
                        doc.CurrentController.select(target)
                        dispatch(decision + "TrackedChange")
                else:
                    dispatch(action + "AllTrackedChanges")
                saved = directory / f"lo-{mode}-{action}.docx"
                step("save", target=saved.name)
                doc.storeAsURL(saved.as_uri(), (option("FilterName", "Office Open XML Text"),))
            with ObservedDocument(evidence, saved, load, family=mode, action=action) as (reopened, step):
                step("reopen", source=source.name)
                outcome = snapshot(reopened)
                outcome["sha256"] = sha(saved)
                case["outcomes"][action] = outcome
                shutil.copyfile(saved, path / saved.name)
                print(mode, action, outcome, flush=True)
    evidence.write_text(json.dumps(report, indent=2), encoding="utf8")
