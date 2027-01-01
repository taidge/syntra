"""Fixed native / scanned PDF sequence. Only regeneration requires the packaged font."""
import hashlib
import json
from pathlib import Path
import pymupdf as pdf

SOURCE = Path(__file__).parent / "fixtures/mixed-chinese.pdf"
PAGES = ["Native start 01234", "春天的公园里有很多鲜花\n我们一起去图书馆看书", "Native middle 05678",
         "这是一个中文识别测试\n今天下午三点开会", "Native end 09012"]


LAYERED = SOURCE.with_name("layered-chinese.pdf")
LAYER_LINES = [
    ["Invoice 00041", "Repeated 123", "今天下午三点开会", "Repeated 123", "Footer 00041"],
    ["Invoice 00042", "这是一个中文识别测试", "Footer 00042"],
]


def generate_layered(font):
    with pdf.open() as doc:
        first = doc.new_page(width=480, height=300)
        with pdf.open() as scan:
            src = scan.new_page(width=480, height=300)
            src.insert_text((32, 99), "Repeated 123", fontsize=21)
            src.insert_text((32, 151), LAYER_LINES[0][2], fontname="CJK", fontfile=font, fontsize=24)
            src.insert_text((32, 203), "Repeated 123", fontsize=21)
            pix = src.get_pixmap(matrix=pdf.Matrix(3, 3), colorspace=pdf.csGRAY)
            first.insert_image(first.rect, pixmap=pix)
        # Logical order differs from stream order. Only the first occurrence
        # of Repeated 123 is covered by an invisible searchable text layer.
        first.insert_text((32, 268), LAYER_LINES[0][-1], fontsize=18)
        first.insert_text((32, 99), "Repeated 123", fontsize=21, render_mode=3)
        first.insert_text((32, 36), LAYER_LINES[0][0], fontsize=18)
        second = doc.new_page(width=300, height=480)
        with pdf.open() as scan:
            src = scan.new_page(width=400, height=140)
            src.insert_text((32, 75), LAYER_LINES[1][1], fontname="CJK", fontfile=font, fontsize=24)
            pix = src.get_pixmap(matrix=pdf.Matrix(3, 3), colorspace=pdf.csGRAY)
            second.insert_image(pdf.Rect(80, 40, 220, 440), rotate=90, pixmap=pix)
        second.insert_text((268, 448), LAYER_LINES[1][-1], fontsize=18, rotate=90)
        second.insert_text((36, 448), LAYER_LINES[1][0], fontsize=18, rotate=90)
        second.set_rotation(90)
        doc.save(LAYERED, deflate=True, no_new_id=True)


def generate(font):
    with pdf.open() as doc:
        for i, text in enumerate(PAGES):
            page = doc.new_page(width=480, height=300)
            if i % 2 == 0:
                page.insert_text((32, 75), text, fontsize=20)
                continue
            with pdf.open() as scan:
                src = scan.new_page(width=480, height=300)
                src.insert_text((32, 75), text, fontname="CJK", fontfile=font, fontsize=24, lineheight=2)
                pix = src.get_pixmap(matrix=pdf.Matrix(3, 3), colorspace=pdf.csGRAY)
                page.insert_image(page.rect, pixmap=pix)
        doc.save(SOURCE, deflate=True, no_new_id=True)


def inspect(data):
    assert data == SOURCE.read_bytes()
    with pdf.open(stream=data, filetype="pdf") as doc:
        assert len(doc) == len(PAGES)
        for i, page in enumerate(doc):
            assert page.get_text().strip() == ("" if i % 2 else PAGES[i])
            assert len(page.get_image_info()) == i % 2
    return hashlib.sha256(data).hexdigest()


def distance(expected, actual):
    # The fixture has short Chinese lines. Compute edit distance per line so
    # that transposing lines can never be hidden by concatenation.
    row = list(range(len(actual) + 1))
    for i, left in enumerate(expected, 1):
        above, row = row, [i]
        for j, right in enumerate(actual, 1):
            row.append(min(row[j-1]+1, above[j]+1, above[j-1]+(left != right)))
    return row[-1]


def writer_pages(report, files):
    assert any("OCR" in warning for warning in report["warnings"])
    saved = [[]]
    for block in json.loads(files["mixed-writer.json"]):
        if block["type"] == "PageBreak":
            saved.append([])
        else:
            assert block["type"] == "Paragraph"
            saved[-1].append("".join(run["text"] for run in block["runs"]))
    assert ["\n".join(lines) for lines in saved] == report["pages"]
    return saved


def check_layered(report, files):
    data = files[LAYERED.name]
    assert data == LAYERED.read_bytes()
    with pdf.open(stream=data, filetype="pdf") as doc:
        assert [p.rotation for p in doc] == [0, 90]
        assert doc[0].get_text().splitlines() == ["Footer 00041", "Repeated 123", "Invoice 00041"]
        assert doc[1].get_text().splitlines() == ["Footer 00042", "Invoice 00042"]
        assert [t["type"] for t in doc[0].get_texttrace()] == [0, 3, 0]
        for page, box in zip(doc, [(0, 0, 480, 300), (40, 80, 440, 220)], strict=True):
            images = page.get_image_info()
            assert len(images) == 1
            assert tuple(pdf.Rect(images[0]["bbox"]) * page.rotation_matrix) == box
    saved = writer_pages(report, files)
    assert len(saved) == 2
    for lines, expected in zip(saved, LAYER_LINES):
        assert len(lines) == len(expected)
        for text, original in zip(lines, expected):
            assert text == original or (not original.isascii() and "".join(text.split()) == original), lines
    return dict(source_sha256=hashlib.sha256(data).hexdigest(), pages=saved, rotations=[0, 90],
                hidden_copies=1, visible_occurrences=saved[0].count("Repeated 123"))


def check(report, files):
    source = inspect(files[SOURCE.name])
    saved = writer_pages(report, files)
    assert len(saved) == len(PAGES)
    scans, total, errors = {}, 0, 0
    for i, (page, text) in enumerate(zip(saved, PAGES, strict=True)):
        if i % 2 == 0:
            assert page == [text], (i+1, page)
            continue
        lines = text.splitlines()
        assert len(page) == len(lines)
        actual = ["".join(line.split()) for line in page]
        changes = [distance(a, b) for a, b in zip(lines, actual)]
        size = sum(map(len, lines))
        scans[str(i+1)] = dict(expected=lines, actual=actual, errors=changes, characters=size)
        total += size
        errors += sum(changes)
    assert errors == 0, scans
    return dict(source_sha256=source, native_pages=[1, 3, 5], scans=scans, characters=total,
                errors=errors, character_error_rate=errors/total, exact=errors == 0)


if __name__ == "__main__":
    import sys
    generate(sys.argv[1])
    generate_layered(sys.argv[1])
    print(inspect(SOURCE.read_bytes()))
