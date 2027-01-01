"""Recreate the independent dynamic-array source with XlsxWriter 3.2.9."""
from datetime import datetime
from pathlib import Path
import xlsxwriter


def generate():
    with xlsxwriter.Workbook(Path(__file__).with_name("spill.xlsx"), {"in_memory": True}) as book:
        book.set_properties({"created": datetime(2024, 1, 1)})
        sheet = book.add_worksheet("Data")
        sheet.write_number("A1", 2)
        sheet.write_number("B1", 2)
        sheet.write_dynamic_array_formula("C2:D3", "=SEQUENCE(A1,2,5,B1)", None, 5)
        sheet.write_number("D2", 7)
        sheet.write_number("C3", 9)
        sheet.write_number("D3", 11)
        sheet.write_string("D6", "STOP")
        sheet.write_formula("F1", "=SUM(ANCHORARRAY(C2))", None, 32)
        sheet.write_formula("F2", "=D2+1", None, 8)
        sheet.write_array_formula("H2:H3", "=A1:A2+2", None, 4)
        sheet.write_number("H3", 2)
        sheet.write_formula("J2", '="C2#"', None, "C2#")


if __name__ == "__main__":
    generate()
