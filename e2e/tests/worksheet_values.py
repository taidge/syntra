"""Read stored worksheet values without date coercion or formula evaluation."""
import hashlib
from xml.etree import ElementTree as ET
from zipfile import ZipFile


SERIALS = (0, 1, 59, 60, 61, 61 + 123 / 86400000, 61.5)


def edited_rows():
    return [(a, a + 1) for a in (*SERIALS[:4], 90.5, *SERIALS[5:])]


def check_saved_dates(file, mode, check):
    with ZipFile(file) as package:
        props = ET.fromstring(package.read("xl/workbook.xml")).find("{*}workbookPr")
        epoch = props.get("date1904", "0") if props is not None else "0"
        check.expect("date1904", {"true":"1", "false":"0"}.get(epoch, epoch), "1" if mode == "dates-1904" else "0")
        sheet = ET.fromstring(package.read("xl/worksheets/sheet1.xml"))
        cells = {c.get("r"): c for c in sheet.iterfind(".//{*}c")}
        for i, row in enumerate(edited_rows(), 1):
            for column, value in zip("AB", row):
                address = f"{column}{i}"
                check.step("package", part="xl/worksheets/sheet1.xml", cell=address)
                c = cells[address]
                check.expect("type", c.get("t", "n"), "n")
                check.expect("serial", float(c.findtext("{*}v")), value, tolerance=1e-10)
            check.expect("formula", cells[f"B{i}"].findtext("{*}f"), f"A{i}+1")
        check.step("package", part="xl/styles.xml", cell="A5")
        styles = ET.fromstring(package.read("xl/styles.xml"))
        xfs = styles.find("{*}cellXfs")
        def number_format(address):
            return xfs[int(cells[address].get("s", 0))].get("numFmtId", "0")
        check.expect("changed format", number_format("A5") != number_format("A6"), True)
    return hashlib.sha256(file.read_bytes()).hexdigest()


def check_strings(file, check):
    with ZipFile(file) as package:
        check.step("package", part="xl/worksheets/sheet1.xml", cell="C1")
        xml = ET.fromstring(package.read("xl/worksheets/sheet1.xml"))
        cells = {c.get("r"): c for c in xml.iterfind(".//{*}c")}
        shared = "xl/sharedStrings.xml"

        def text(address):
            check.step("package", part="xl/worksheets/sheet1.xml", cell=address)
            cell = cells.get(address)
            if cell is None:
                return None
            check.expect("formula", cell.findtext("{*}f"), None)
            kind = cell.get("t", "n")
            if kind == "n" and cell.find("{*}v") is None:
                return None
            if kind == "s":
                strings = ET.fromstring(package.read(shared))
                index = int(cell.findtext("{*}v"))
                check.expect("string index", 0 <= index < len(strings), True)
                value = strings[index]
            else:
                check.expect("type", kind, "inlineStr")
                value = cell.find("{*}is")
            return "".join(t.text or "" for t in value.iterfind(".//{*}t"))

        check.expect("blank", text("A1"), None)
        check.expect("text", text("C1"), "00123")
        blank = text("B1")
        if blank is None:
            return "blank"
        check.expect("text", blank, "")
        return "shared string" if cells["B1"].get("t") == "s" else "inline string"


def inspect_copy(file, mode):
    from office_observation import Observation
    check = Observation(None, None, {}, lambda: None)
    with check.package(file):
        if mode in ("dates-1900", "dates-1904"):
            return dict(sha256=check_saved_dates(file, mode, check))
        if mode not in ("values", "values-roundtrip"):
            raise ValueError(mode)
        return dict(sha256=hashlib.sha256(file.read_bytes()).hexdigest(),
                    empty_string_after_save=check_strings(file, check))


if __name__ == "__main__":
    import json
    from pathlib import Path
    import sys
    print(json.dumps(inspect_copy(Path(sys.argv[1]), sys.argv[2])))
