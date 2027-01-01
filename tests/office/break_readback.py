"""Independently compare downloaded tracked breaks with Writer's actual decisions."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path

import pymupdf
import writer_folios as folios

from writer_readback import SCRIPTS, digest, readback


def verify(folder, packages, observed):
    assert observed["observer_sha256"] == digest(SCRIPTS/"writer_breaks.py")
    results = {}
    for stem, raw in packages.items():
        stage = stem.rsplit("-", 1)[1]
        marks = folios.break_document(raw, stage)
        expected_marks = [["Insert" if tag == "ins" else "Delete", author] for tag,author in marks]
        for action in (("Accept","Reject") if marks else ("Open",)):
            name = stem+"-"+action
            assert name in observed["cases"], (name,"missing decision")
            case = observed["cases"][name]
            assert case["sha256"] == sha256(raw).hexdigest(), (name,"DOCX digest")
            pdf = folder/(name+".pdf")
            assert case["pdf_sha256"] == digest(pdf), (name,"PDF digest",case["pdf_sha256"],digest(pdf))
            before, after = case["before"], case["after"]
            assert not after["changes"], (name,"remaining changes",after["changes"])
            actual_marks = [m[:2] for m in before["changes"]]
            difference = None
            if marks and not actual_marks:
                # Writer 26.8 treats every tracked break as an ordinary break.
                # Restrict this exception to the exact text split, including
                # the deleted break, with no change on either command.
                difference = "untracked_run_breaks"
                words = ["North", "Mid", "South"] if stage == "pending" else ["NorthMid", "South"]
            else:
                assert actual_marks == expected_marks, (name,"redlines",expected_marks,actual_marks)
                target = stage if action == "Open" else "rejected" if action == "Reject" else (
                    "partial" if stage == "partial" else "accepted")
                words = folios.BREAK_STAGES[target][0]
            expected_tree = [["body", word] for word in [*words,"Closing"]]
            assert after["tree"] == expected_tree, (name,"paragraphs",expected_tree,after["tree"])
            if difference:
                assert before == after, (name,"untracked changes",before,after)
            labels = [(f"Title{i}", word, "Intro") for i,word in enumerate(words,1)]
            labels.append(("Title11","Closing","Intro"))
            with pymupdf.open(pdf) as doc:
                pages = folios.check_pages(doc,labels,False,fields=True)["sheets"]
            results[name] = dict(**case, difference=difference, pages=pages)
    assert observed["cases"].keys() == results.keys()
    return results


def inline_chunks():
    return [" ".join(f"{letter}{i:03}" for i in range(224)) for letter in "NMS"]


def inline_pages(pdf, split):
    """Check the same printed text and running fields in Word and Writer."""
    chunks = inline_chunks()
    pages = []
    with pymupdf.open(pdf) as doc:
        for i, page in enumerate(doc, 1):
            assert abs(page.rect.width-360) <= 1 and abs(page.rect.height-432) <= 1
            words = page.get_text("words")
            assert [w[4] for w in words if w[1] < 59] == [f"Title{i}"]
            assert [w[4] for w in words if w[3] > 373] == ["Intro"]
            text = "".join(w[4] for w in words if w[1] >= 59 and w[3] <= 373)
            assert text, (pdf,"empty page",i)
            pages.append(text)
    assert "".join(pages) == "".join(chunks).replace(" ",""), (pdf,"body")
    if split:
        starts = [i for i,p in enumerate(pages) if p.startswith(("N000","M000","S000"))]
        assert len(starts) == 3 and all(b-a >= 2 for a,b in zip(starts, starts[1:]+[len(pages)]))
    return [[p[:4], p[-4:]] for p in pages]


def verify_inline(folder, raw, observed):
    """Use the paragraph text and printed boundaries independently of DOM layout."""
    assert observed["observer_sha256"] == digest(SCRIPTS/"writer_breaks.py")
    chunks = inline_chunks()
    assert observed["cases"].keys() == {"inline-pending-"+a for a in ("Accept","Reject")}
    decisions = {}
    for action in ("Accept","Reject"):
        name = "inline-pending-"+action
        case = observed["cases"][name]
        pdf = folder/(name+".pdf")
        assert case["sha256"] == sha256(raw).hexdigest()
        assert case["pdf_sha256"] == digest(pdf)
        before, after = case["before"], case["after"]
        assert not after["changes"]
        marks = [change[:2] for change in before["changes"]]
        assert marks in ([], [["Insert","Ada"],["Insert","Ben"]]), (name,"redlines")
        if not marks:
            assert before == after, (name,"untracked changes")
        split = action == "Accept" or not marks
        assert after["tree"] == [["body", s] for s in (chunks if split else ["".join(chunks)])], (name,"paragraphs")
        decisions[action] = dict(pdf_sha256=case["pdf_sha256"], marks=marks,
                                 pages=inline_pages(pdf, split))
    assert decisions["Accept"]["marks"] == decisions["Reject"]["marks"]
    missing = not decisions["Accept"]["marks"]
    if missing:
        assert decisions["Accept"]["pages"] == decisions["Reject"]["pages"]
    return dict(source_sha256=sha256(raw).hexdigest(), decisions=decisions, version=observed["version"],
                difference="untracked_run_breaks" if missing else None)


def collect_inline(folder, uno_python, soffice):
    raw = folios.source("folio-break-flow")
    observed = readback(folder, {"inline-pending":raw}, "breaks", uno_python, soffice)
    result = verify_inline(folder, raw, observed)
    controls = []
    for fault in ("wrong-author","lost-paragraph","stale-pdf"):
        bad = deepcopy(observed)
        case = bad["cases"]["inline-pending-Reject"]
        if fault == "wrong-author":
            case["before"]["changes"] = [["Insert","Unknown"]]
        elif fault == "lost-paragraph":
            case["after"]["tree"].pop()
        else:
            case["pdf_sha256"] = "0"*64
        try:
            verify_inline(folder, raw, bad)
        except AssertionError:
            controls.append("inline-break-"+fault)
        else:
            raise AssertionError(fault)
    return result, controls


def collect(folder, reports, uno_python, soffice):
    from browser_inputs import BROWSERS
    packages = {"source-pending":folios.source("folio-breaks")}
    for _, project, _, files in reports:
        for stage in folios.BREAK_STAGES:
            packages[BROWSERS[project]+"-breaks-"+stage] = files["breaks-"+stage+".docx"]
    assert len(packages) == 9
    observed = readback(folder, packages, "breaks", uno_python, soffice)
    cases = verify(folder, packages, observed)
    controls = []
    for label,action,stage in [("missing-break-decision","Accept","missing decision"),
                               ("wrong-break-author","Reject","redlines"),
                               ("wrong-break-text","Reject","paragraphs"),
                               ("swapped-break-print","Reject","PDF digest")]:
        bad = deepcopy(observed)
        case = bad["cases"]["source-pending-Reject"]
        if label == "missing-break-decision":
            del bad["cases"]["source-pending-Accept"]
        elif label == "wrong-break-author":
            case["before"]["changes"] = [["Delete","Unknown"]]
        elif label == "wrong-break-text":
            case["after"]["tree"][0][1] = "South"
        else:
            case["pdf_sha256"] = bad["cases"]["chromium-breaks-accepted-Open"]["pdf_sha256"]
        try:
            verify(folder, packages, bad)
        except AssertionError as exc:
            assert exc.args[0][:2]==("source-pending-"+action,stage), (label,exc.args)
            controls.append(label)
        else:
            raise AssertionError(label)
    return dict(version=observed["version"], validator_sha256=digest(Path(__file__)), cases=cases,
                differences=[k for k,c in cases.items() if c["difference"]]), controls
