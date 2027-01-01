"""Compare a merged cell in Writer's live table model with its own PDF."""
from hashlib import sha256
from io import BytesIO
from zipfile import ZipFile

from lxml import etree as ET
import pymupdf

from print_probes import digest, pages
from table_pages import W, replace_part
from writer_readback import SCRIPTS, readback


def paragraphs(data):
    """Keep the outer merge, row heights and every paragraph, dropping only the inner grid."""
    part = "word/document.xml"
    with ZipFile(BytesIO(data)) as source:
        root = ET.fromstring(source.read(part))
        outer, inner = root.iter(W+"tbl")
        for row in inner.findall(W+"tr"):
            cell, = row.findall(W+"tc")
            paragraph, = cell.findall(W+"p")
            inner.addprevious(paragraph)
        inner.getparent().remove(inner)
        assert len(list(outer.iter(W+"trHeight"))) in (94, 95)
        return replace_part(source, part, root)


def check_cells(snapshot, left, edited, flat, numbers):
    assert snapshot["before"] == snapshot["after"] and not snapshot["before"]["changes"]
    x = [f"X{i:05}" for i in range(129)]
    if edited:
        x[93] += "!"
    marks = (1, 50, 88)
    for index, number in zip(marks, numbers, strict=True):
        x[index] += number
    y = [f"Y{i:02}" for i in range(95 if left else 66)]
    assert snapshot["before"]["tree"][-1] == ["body", " ".join(x[95 if left else 94:])]
    notes = snapshot["notes"]
    assert not notes["endnotes"]
    assert len(notes["footnotes"]) == 3
    for i, note in enumerate(notes["footnotes"]):
        assert note["before"] == str(marks[i])[-1] and note["paragraphs"] == [f"Note{i}"]
    owner, single, merged, adjacent = ("A1", "B", x[:95], y) if left else ("B1", "A", y, x[:94])
    outer = {f"{single}{i}":[word] for i, word in enumerate(adjacent, 1)}
    if flat:
        outer[owner] = merged
        expected = [outer]
    else:
        inner = {f"A{i}":[word] for i, word in enumerate(merged[:-1], 1)}
        outer[owner] = [inner, merged[-1]]
        expected = [inner, outer]
    # Check both UNO views. The plain string of a nested cell can expose
    # just its first word, even when every row is still in the model.
    for table, actual in zip(expected, notes["tables"], strict=True):
        assert table.keys() == actual.keys(), ("addresses", table.keys() ^ actual.keys())
        for address, blocks in table.items():
            assert blocks == actual[address], ("cell contents", address)


def observe(folder, documents, version, uno_python, soffice, measure, check_edit):
    inputs = {}
    for stem, (case, edited, path) in documents.items():
        inputs[stem] = path.read_bytes()
        if edited or stem.endswith("-reopened"):
            inputs[stem+"-flat"] = paragraphs(inputs[stem])
    observation = readback(folder, inputs, "breaks", uno_python, soffice)
    assert observation["version"] == version.split()[1]
    assert observation["observer_sha256"] == digest(SCRIPTS/"writer_breaks.py")
    assert observation["cases"].keys() == {stem+"-Open" for stem in inputs}
    result = {}
    for stem, data in inputs.items():
        flat = stem.endswith("-flat")
        case, edited, path = documents[stem.removesuffix("-flat")]
        name = stem+"-Open"
        item = observation["cases"][name]
        pdf = folder/(name+".pdf")
        assert item["sha256"] == sha256(data).hexdigest() and item["pdf_sha256"] == digest(pdf)
        # Page-restarted numbering can change when the inner grid is removed.
        # Use the printed note labels to check all three *live* references.
        with pymupdf.open(pdf) as rendered:
            footers = [w[4] for page in rendered for w in page.get_text("words") if "Note" in w[4]]
        assert len(footers) == 3
        numbers = []
        for i, label in enumerate(footers):
            number, note = label.split("Note")
            assert number.isdecimal() and note == str(i), (name, label)
            numbers.append(number)
        try:
            check_cells(item, case == "fixed-left", edited, flat, numbers)
        except AssertionError as error:
            raise AssertionError(name, "UNO before print", *error.args) from error
        if not flat:
            assert pages(pdf) == pages(path.with_suffix(".pdf")), (stem, "UNO vs command line")
        elif edited:
            check_edit(folder/(case+"-reopened-flat-Open.pdf"), pdf, case)
        else:
            layout = measure(case, pdf, native=True)
            assert not any(d.startswith("missing") for d in layout["differences"]), (stem, layout)
        result[stem] = dict(docx=item["sha256"], pdf=item["pdf_sha256"], references=numbers)
    return result
