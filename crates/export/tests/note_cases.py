"""Independent cell, author and position checks for the two sparse sheets."""
from openpyxl.utils.cell import get_column_letter


def expected(edited):
    origin, blank, offscreen = ("B2", "C3", "AB61") if edited else ("A1", "B2", "AA60")
    return {
        "Sparse": {
            origin: ["Lin & Co.", "Remove with origin"],
            blank: ["周", " 空白格\n第二行 "],
            offscreen: ["Lin & Co.", "Keep <0007> & text"],
        },
        "Unchanged": {"AA60": ["Pat", "Same address"]},
    }


def check(book, edited):
    assert book.sheetnames == ["Sparse", "Unchanged"]
    data = {sheet.title: {cell.coordinate: [cell.comment.author, cell.comment.text]
                         for row in sheet for cell in row if cell.comment} for sheet in book}
    assert data == expected(edited), data
    first = book["Sparse"]
    assert first["AB61" if edited else "AA60"].value == "0007"
    assert first["C3" if edited else "B2"].value is None


def check_calc(item):
    for field in ("notes", "reopened_notes"):
        assert from_uno(item[field]) == expected(item["mode"] == "notes-edited"), item


def from_uno(notes):
    data = {}
    for title, records in notes.items():
        data[title] = {get_column_letter(col + 1) + str(row + 1): [author, text]
                       for row, col, author, text in records}
        assert len(data[title]) == len(records)
    return data
