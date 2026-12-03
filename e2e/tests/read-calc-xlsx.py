"""Read standard XLSX formula caches and defined names from the exported bytes on stdin."""
import io
import json
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile

ns = {"s": "http://schemas.openxmlformats.org/spreadsheetml/2006/main"}
with ZipFile(io.BytesIO(sys.stdin.buffer.read())) as archive:
    workbook = ET.fromstring(archive.read("xl/workbook.xml"))
    sheet_index = int(sys.argv[1]) if len(sys.argv) > 1 else 1
    sheet = ET.fromstring(archive.read(f"xl/worksheets/sheet{sheet_index}.xml"))
    formulas = {
        cell.attrib["r"]: {
            "formula": cell.findtext("s:f", namespaces=ns),
            "cached": cell.findtext("s:v", namespaces=ns),
            "type": cell.get("t", "n"),
        }
        for cell in sheet.findall(".//s:c", ns)
        if cell.find("s:f", ns) is not None
    }
    names = {
        item.attrib["name"]: item.text
        for item in workbook.findall("s:definedNames/s:definedName", ns)
    }
print(json.dumps({"formulas": formulas, "names": names}))
