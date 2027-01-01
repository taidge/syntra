"""Generate a two-sheet XLSX with notes on visible, empty and off-screen cells."""
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

from lxml import etree as ET
from openpyxl import Workbook
from openpyxl.comments import Comment
from openpyxl.styles import Font


def build():
    book = Workbook()
    sheet = book.active
    sheet.title = "Sparse"
    sheet["A1"] = "Origin"
    sheet["A1"].comment = Comment("Remove with origin", "Lin & Co.")
    sheet["B2"].comment = Comment(" 空白格\n第二行 ", "周")
    sheet["Z50"] = "Viewport edge"
    sheet["AA60"] = "0007"
    sheet["AA60"].font = Font(name="Calibri", bold=True)
    sheet["AA60"].comment = Comment("Keep <0007> & text", "Lin & Co.")
    peer = book.create_sheet("Unchanged")
    peer["AA60"] = "Second sheet"
    peer["AA60"].comment = Comment("Same address", "Pat")

    data = BytesIO()
    book.save(data)
    result = BytesIO()
    with ZipFile(data) as source, ZipFile(result, "w") as target:
        for path in source.namelist():
            payload = source.read(path)
            if path == "xl/styles.xml":
                # openpyxl writes font properties in a different order to the SDK.
                styles = ET.fromstring(payload)
                order = "b sz color name family scheme".split()
                for font in styles.findall("{*}fonts/{*}font"):
                    font[:] = sorted(font, key=lambda child: order.index(ET.QName(child).localname))
                payload = ET.tostring(styles)
            elif path == "docProps/core.xml":
                props = ET.fromstring(payload)
                for key in ("created", "modified"):
                    props.find("{*}"+key).text = "2026-01-01T00:00:00Z"
                payload = ET.tostring(props)
            entry = ZipInfo(path)
            entry.create_system = 0
            target.writestr(entry, payload, compress_type=ZIP_DEFLATED)
    return result.getvalue()


if __name__ == "__main__":
    Path(__file__).with_name("fixtures").joinpath("sparse-structure.xlsx").write_bytes(build())
