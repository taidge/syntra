"""Generate a standard tracked DOCX or inspect the paragraph anchors of exported DOCX files."""
import io
import json
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile, ZIP_DEFLATED

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG = "http://schemas.openxmlformats.org/package/2006"
DATE = "2025-03-04T05:06:07Z"


def fixture():
    def run(text, tag="t"):
        return f'<w:r><w:{tag} xml:space="preserve">{text}</w:{tag}></w:r>'

    def change(kind, number, author, text):
        return (f'<w:{kind} w:id="{number}" w:author="{author}" w:date="{DATE}">'
                + run(text, "delText" if kind == "del" else "t") + f'</w:{kind}>')

    def numbered(level, runs):
        return (f'<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/>'
                f'</w:numPr></w:pPr>{runs}</w:p>')

    header = run("Review ") + change("del", 1, "Alex", "draft") + change("ins", 2, "Blair", "final")
    left = run("North") + change("ins", 3, "Blair", "+")
    right = run("South") + change("del", 4, "Alex", "X")
    child = run("Stage") + change("ins", 5, "Blair", "!")
    body = (f'<w:p>{header}</w:p><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/>'
            f'<w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:p>{left}</w:p></w:tc>'
            f'<w:tc><w:p>{right}</w:p></w:tc></w:tr></w:tbl>'
            + numbered(0, run("Milestones")) + numbered(1, child) + '<w:p>' + run("End") + '</w:p>')
    numbering = "".join(
        f'<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="decimal"/>'
        f'<w:lvlText w:val="%{level + 1}."/><w:pPr><w:ind w:left="{720 * (level + 1)}" '
        f'w:hanging="360"/></w:pPr></w:lvl>' for level in [0, 1])
    doc_type = "application/vnd.openxmlformats-officedocument.wordprocessingml."
    parts = {
        "[Content_Types].xml": f'<Types xmlns="{PKG}/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            f'<Override PartName="/word/document.xml" ContentType="{doc_type}document.main+xml"/>'
            f'<Override PartName="/word/numbering.xml" ContentType="{doc_type}numbering+xml"/></Types>',
        "_rels/.rels": f'<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" '
            f'Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>',
        "word/_rels/document.xml.rels": f'<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" '
            f'Type="{REL}/numbering" Target="numbering.xml"/></Relationships>',
        "word/document.xml": f'<w:document xmlns:w="{W}"><w:body>{body}<w:sectPr/></w:body></w:document>',
        "word/numbering.xml": f'<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0">'
            f'<w:multiLevelType w:val="multilevel"/>{numbering}</w:abstractNum>'
            '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>',
    }
    data = io.BytesIO()
    with ZipFile(data, "w", ZIP_DEFLATED) as archive:
        for name, xml in parts.items():
            archive.writestr(name, xml)
    return data.getvalue()


def inspect(data):
    ns = {"w": W}
    w = "{" + W + "}"
    with ZipFile(io.BytesIO(data)) as archive:
        body = ET.fromstring(archive.read("word/document.xml")).find("w:body", ns)
    locations = {p: f"cell {row},{col}" for table in body.findall("w:tbl", ns)
                 for row, tr in enumerate(table.findall("w:tr", ns))
                 for col, tc in enumerate(tr.findall("w:tc", ns)) for p in tc.findall("w:p", ns)}
    result = []
    for p in body.iter(w + "p"):
        level = p.find("w:pPr/w:numPr/w:ilvl", ns)
        location = locations.get(p, "body" if level is None else "list " + level.attrib[w + "val"])
        accepted, rejected, changes = [], [], []

        def visit(node, state=None):
            kind = node.tag.removeprefix(w)
            if kind in ("ins", "del"):
                state = kind
                token = "delText" if kind == "del" else "t"
                changes.append(dict(kind=kind, text="".join(e.text or "" for e in node.iter(w + token)),
                                    author=node.get(w + "author"), date=node.get(w + "date"),
                                    id=node.get(w + "id")))
            if kind in ("t", "delText"):
                if state != "del":
                    accepted.append(node.text or "")
                if state != "ins":
                    rejected.append(node.text or "")
            for child in node:
                visit(child, state)

        visit(p)
        result.append(dict(location=location, accepted="".join(accepted), rejected="".join(rejected),
                           changes=changes))
    return result


if __name__ == "__main__":
    if sys.argv[1] == "fixture":
        sys.stdout.buffer.write(fixture())
    elif sys.argv[1] == "inspect":
        print(json.dumps(inspect(sys.stdin.buffer.read())))
