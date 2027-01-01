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
    shared = []
    if "xl/sharedStrings.xml" in archive.namelist():
        shared = ["".join(node.itertext()) for node in ET.fromstring(
            archive.read("xl/sharedStrings.xml")).findall("s:si", ns)]
    texts = {}
    for cell in sheet.findall(".//s:c", ns):
        if cell.get("t") == "s":
            texts[cell.attrib["r"]] = shared[int(cell.findtext("s:v", namespaces=ns))]
        elif cell.get("t") == "inlineStr":
            texts[cell.attrib["r"]] = "".join(cell.find("s:is", ns).itertext())
    arrays = {cell.attrib["r"]: f.attrib["ref"]
              for cell in sheet.findall(".//s:c", ns)
              if (f := cell.find("s:f", ns)) is not None and f.get("t") == "array"}
    caches = {cell.attrib["r"]: cell.findtext("s:v", namespaces=ns)
              for cell in sheet.findall(".//s:c", ns)} if arrays else {}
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
print(json.dumps({"formulas": formulas, "names": names, "texts": texts, "arrays": arrays, "caches": caches}))
