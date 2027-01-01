"""Independent expectations for Strict qualified measurements and native export units."""
from zipfile import ZipFile

from lxml import etree as ET

PARTS = {"docx": "word/document.xml", "xlsx": "xl/drawings/drawing1.xml", "pptx": "ppt/slides/slide1.xml"}
SOURCES = {"strict-units." + ext for ext in PARTS}

# Source attribute, lexical value, native integer after editing, and (only for
# affected fields) the integer type incorrectly required by SDK 3.5.1.
FIELDS = {
    "docx": {
        "pgSz": [("w", "180mm", 10205, "UInt32"), ("h", "24.5cm", 13890, "UInt32")],
        "pgMar": [("top", "-0.75in", -1080, "Int32"), ("right", "5pc", 1200, "UInt32"),
                  ("bottom", "12.7mm", 720, "Int32"), ("left", "54pt", 1080, "UInt32"),
                  ("header", "2pi", 480, "UInt32"), ("footer", "0.635cm", 360, "UInt32")],
        "tab": [("pos", "2in", 2880, "Int32")],
        "spacing": [("before", "0.5pc", 120, None), ("after", "1pi", 240, None),
                    ("line", "18pt", 360, None)],
        "ind": [("start", "1.27cm", 720, None), ("end", "-6pt", -120, None),
                ("hanging", "0.25in", 360, None)],
        "sz": [("val", "10.5pt", 21, None)],
    },
    "xlsx": {
        "colOff": [(None, "0.25in", 228600, "Int64")],
        "rowOff": [(None, "6pt", 76200, "Int64")],
        "srcRect": [("l", "12.5%", 12500, "Int32"), ("t", "5%", 5000, "Int32")],
    },
    "pptx": {
        "off": [("x", "75pt", 952500, "Int64"), ("y", "3.125pi", 476250, "Int64")],
        "bodyPr": [("lIns", "0.25in", 228600, "Int32"), ("rIns", "1pc", 152400, "Int32"),
                   ("tIns", "1.5pt", 19050, "Int32"), ("bIns", "0.127cm", 45720, "Int32")],
        "spcPct": [("val", "125%", 125000, "Int32")],
    },
}
# Each mutation starts from a separately validated Strict part.
INVALID = {
    "unsigned-page": ("docx", "pgSz", "w", "-1mm"),
    "unit-exponent": ("docx", "tab", "pos", "1e2pt"),
    "strict-indent": ("docx", "ind", "left", "20"),
    "offset-percent": ("xlsx", "rowOff", None, "5%"),
    "crop-length": ("xlsx", "srcRect", "t", "5pt"),
    "index-length": ("xlsx", "col", None, "2in"),
    "extent-length": ("pptx", "ext", "cx", "5pt"),
    "spacing-length": ("pptx", "spcPct", "val", "5pt"),
    "unknown-inset": ("pptx", "bodyPr", "lIns", "1px"),
}


def read(path):
    with ZipFile(path) as package:
        return ET.fromstring(package.read(PARTS[path.suffix[1:]]))


def key(node, attr):
    return f"{{{ET.QName(node).namespace}}}{attr}" if node.prefix == "w" else attr


def diagnostics(node, attr, value, kind, part):
    # All measured elements and their ancestors have one sibling of that name.
    chain = [node, *node.iterancestors()]
    path = "".join(f"/{n.prefix}:{ET.QName(n).localname}[1]" for n in reversed(chain))
    what = "attribute" if attr else "element"
    if not attr:
        name = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing:" + ET.QName(node).localname
    elif node.prefix == "w":
        name = "http://schemas.openxmlformats.org/wordprocessingml/2006/main:" + attr
    else:
        name = attr
    return dict(id=f"Sch_{what.title()}ValueDataTypeDetailed", type="Schema", part="/"+part, location=path,
                description=f"The {what} '{name}' has invalid value '{value}'. "
                            f"The string '{value}' is not a valid '{kind}' value.")


def check(source, edited):
    ext = source.suffix[1:]
    before, after = read(source), read(edited)
    expected = []
    for tag, fields in FIELDS[ext].items():
        original, = before.findall(".//{*}" + tag)
        exported, = after.findall(".//{*}" + tag)
        for attr, raw, integer, kind in fields:
            target = {"start": "left", "end": "right"}.get(attr, attr)
            assert (original.get(key(original, attr)) if attr else original.text) == raw, (source, tag, attr)
            assert (exported.get(key(exported, target)) if target else exported.text) == str(integer), (edited, tag, target)
            if kind:
                expected.append(diagnostics(original, attr, raw, kind, PARTS[ext]))
    return expected


def controls(files, schemas=None):
    results = {}
    for label, (ext, tag, attr, value) in INVALID.items():
        root = read(files["strict-units."+ext])
        node, = root.findall(".//{*}" + tag)
        if attr:
            node.set(key(node, attr), value)
        else:
            node.text = value
        path = root.getroottree().getpath(node)
        if schemas is not None:
            schema = schemas[{"docx": "wml", "xlsx": "dml-spreadsheetDrawing", "pptx": "pml"}[ext]]
            assert not schema.validate(root), label
            assert schema.error_log.last_error.path == path, (label, schema.error_log.last_error)
        results[label] = path
    return results
