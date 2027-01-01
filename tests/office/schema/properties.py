"""Independent package and value checks for the Strict app properties fixtures."""
from zipfile import ZipFile
from lxml import etree as ET


def check(file, changed, suffix, schema=None):
    base = ("http://schemas.openxmlformats.org/officeDocument/2006" if changed
            else "http://purl.oclc.org/ooxml/officeDocument")
    kind = "extended-properties" if changed else "extendedProperties"
    expected = "docProps/app.xml" if changed else "metadata/properties.xml"
    with ZipFile(file) as package:
        links = ET.fromstring(package.read("_rels/.rels"))
        rel, = [link for link in links if link.get("Type").endswith(("/extended-properties", "/extendedProperties"))]
        assert rel.get("Type") == f"{base}/relationships/{kind}" and rel.get("Target") == expected
        assert rel.get("TargetMode", "Internal") == "Internal"
        types = ET.fromstring(package.read("[Content_Types].xml"))
        part, = [decl.get("PartName") for decl in types
                 if decl.get("ContentType") == "application/vnd.openxmlformats-officedocument.extended-properties+xml"]
        assert part == "/" + expected
        root = ET.fromstring(package.read(expected))
    if schema is not None:
        schema.assertValid(root)
    ep = "{"+base+"/"+kind+"}"
    vt = "{"+base+"/docPropsVTypes}"
    assert root.tag == ep+"Properties"
    values = {"Manager":"林 & Lee", "Company":"新 <Company> & Co." if changed else " A < B ",
              "HyperlinkBase":"https://example.invalid/a/", "Application":"Syntra" if changed else "Fixture"}
    if not changed:
        values["AppVersion"] = "16.0000"
    if suffix == ".docx":
        values["Template"] = "Letter.dotx"
        if not changed:
            values["Pages"] = "9"
    elif suffix == ".pptx":
        values.update(PresentationFormat="Custom", Slides="1", Notes="0")
    else:
        values.update(HeadingPairs=None, TitlesOfParts=None)
        pairs, = root.find(ep+"HeadingPairs")
        titles, = root.find(ep+"TitlesOfParts")
        assert pairs.tag == titles.tag == vt+"vector"
        assert pairs.attrib == {"size":"2", "baseType":"variant"}
        assert [n.tag for n in pairs] == [vt+"variant"]*2
        assert [(n.tag, n.text) for row in pairs for n in row] == [(vt+"lpstr","Worksheets"),(vt+"i4","1")]
        assert titles.attrib == {"size":"1", "baseType":"lpstr"}
        assert [(n.tag, n.text) for n in titles] == [(vt+"lpstr","Data")]
    assert len(root) == len(values) and {n.tag:n.text for n in root} == {ep+k:v for k,v in values.items()}, file
