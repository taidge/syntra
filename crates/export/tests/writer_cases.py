"""Fixed expectations for the multi-author review fixture, independent of the editor."""
from datetime import datetime
from hashlib import sha256
import json
from pathlib import Path
import runpy

ROOT = Path(__file__).resolve().parents[3]
INSPECTOR = ROOT / "e2e/tests/writer-revision-docx.py"
TOOL = runpy.run_path(str(INSPECTOR))
compare = runpy.run_path(str(INSPECTOR.with_name("writer_review.py")))["compare"]
MODES = ("mixed", "saved", "partial", "accepted", "rejected")
SOURCE = "review-mixed.docx"
LOCATIONS = ["body", "cell 0,0", "cell 0,1", "list 0", "list 1", "body"]
MARKS = [(0, "del", "Alex", "draft"), (0, "ins", "Blair", "final"),
         (1, "ins", "Blair", "+"), (2, "del", "Alex", "X"), (4, "ins", "Blair", "!")]


def expectations(mode, action=None):
    assert mode in MODES
    if action == "Individual":
        mode = "partial"
    accepted = ["Review final", "North+", "South", "Milestones", "Stage!", "End"]
    rejected = ["Review draft", "North", "SouthX", "Milestones", "Stage", "End"]
    visible = ["Review draftfinal", "North+", "SouthX", "Milestones", "Stage!", "End"]
    marks = MARKS
    if mode == "partial":
        accepted[1] = visible[1] = "North"
        rejected[4] = "Stage!"
        marks = [m for m in marks if m[0] not in (1, 4)]
    if action == "Accept" or mode == "accepted":
        return accepted, accepted, accepted, []
    if action == "Reject" or mode == "rejected":
        return rejected, rejected, rejected, []
    return accepted, rejected, visible, marks


def check(data, filename, action=None):
    mode = Path(filename).stem.removeprefix("review-")
    accepted, rejected, _, expected = expectations(mode, action)
    paragraphs = TOOL["inspect"](data)
    assert [p["location"] for p in paragraphs] == LOCATIONS
    assert [p["accepted"] for p in paragraphs] == accepted
    assert [p["rejected"] for p in paragraphs] == rejected
    marks = []
    ids = set()
    for index, paragraph in enumerate(paragraphs):
        for m in paragraph["changes"]:
            assert m["id"] and m["id"].isdecimal() and int(m["id"]) not in ids
            ids.add(int(m["id"]))
            assert m["date"] and datetime.fromisoformat(m["date"].replace("Z", "+00:00")) == datetime.fromisoformat("2025-03-04T05:06:07+00:00")
            marks.append((index, m["kind"], m["author"], m["text"]))
    assert marks == expected
    return dict(accepted=accepted, rejected=rejected, marks=marks)


def digest(file):
    return sha256(file.read_bytes()).hexdigest()


def verify_observations(folder):
    report = json.loads((folder / "writer-evidence.json").read_bytes())
    assert report["version"] and report["os"]
    assert report["observer_sha256"] == digest(INSPECTOR.with_name("writer_review.py"))
    assert report["driver_sha256"] == digest(INSPECTOR.with_name("writer_downloads.py"))
    assert report["runner_sha256"] == digest(INSPECTOR.with_name("check-writer-revisions-lo.py"))
    assert set(report["cases"]) == set(MODES)
    assert (folder / SOURCE).read_bytes() == (Path(__file__).parent / "fixtures" / SOURCE).read_bytes() == TOOL["fixture"]()
    for mode, case in report["cases"].items():
        source = folder / f"review-{mode}.docx"
        assert case["sha256"] == digest(source)
        check(source.read_bytes(), source.name)
        actions = {"Accept", "Reject"} if mode in ("mixed", "saved", "partial") else set()
        if mode == "mixed":
            actions.add("Individual")
        assert case["outcomes"].keys() == actions
        for action, observed in [(None, case["before"]), *case["outcomes"].items()]:
            _, _, visible, marks = expectations(mode, action)
            paths = ["body", "A1", "B1", "list 0", "list 1", "body"]
            target = folder / f"lo-{mode}-{action}.docx" if action else source
            expected = dict(tree=[[k, v] for k, v in zip(paths, visible, strict=True)],
                            changes=[["Insert" if kind == "ins" else "Delete", author, text, [2025, 3, 4, 5, 6, 7]]
                                     for _, kind, author, text in marks])
            if action:
                expected["sha256"] = digest(target)
            compare(expected, observed, file=target.name, action=action or "Open",
                    stage="reopen" if action else "open")
            if action:
                check(target.read_bytes(), source.name, action)
    return report


def verify_file(folder, family, verify):
    output = folder / f"{family}-comparison.json"
    result = dict(result="running")
    output.write_text(json.dumps(result), encoding="utf8")
    try:
        report = verify(folder)
    except Exception as error:
        detail = error.args[0] if error.args and isinstance(error.args[0], dict) else str(error)
        result.update(result="failed", difference=detail)
        raise
    else:
        result.update(result="passed", version=report["version"])
        return report
    finally:
        output.write_text(json.dumps(result, indent=2, ensure_ascii=False), encoding="utf8")


if __name__ == "__main__":
    import sys
    verify_file(Path(sys.argv[1]), "writer", verify_observations)
    print("Writer redlines and reopened trees verified")
