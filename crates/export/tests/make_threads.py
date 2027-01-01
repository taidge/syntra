"""Add hand-authored MS-XLSX conversations to the independent sparse workbook."""
from pathlib import Path
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

from lxml import etree as ET

FIXTURES = Path(__file__).parent/"fixtures"
NS = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments"
REL = "http://schemas.microsoft.com/office/2017/10/relationships/"
XR = "http://schemas.microsoft.com/office/spreadsheetml/2014/revision"
MC = "http://schemas.openxmlformats.org/markup-compatibility/2006"


def guid(number):
    return "{ABCDEF00-1111-4222-8333-%012d}" % number


def build():
    with ZipFile(FIXTURES/"sparse-structure.xlsx") as source:
        parts = {name: source.read(name) for name in source.namelist()}

    def add(path, owner, kind, mime, root):
        links = ET.fromstring(parts[owner])
        ET.SubElement(links, "{%s}Relationship" % ET.QName(links).namespace,
                      Id="people" if kind == "person" else "thread", Type=REL+kind, Target="/"+path)
        parts[owner] = ET.tostring(links)
        ET.SubElement(types, "{%s}Override" % ET.QName(types).namespace, PartName="/"+path,
                      ContentType="application/vnd.ms-excel."+mime+"+xml")
        parts[path] = ET.tostring(root, encoding="utf-8")

    types = ET.fromstring(parts["[Content_Types].xml"])
    people = ET.Element("personList", nsmap={None:NS})
    for i, name in enumerate(["Lee", "赵", "Lee"], 1):
        ET.SubElement(people, "person", id=guid(i), displayName=name, userId=f"user-{i}", providerId="None")
    add("xl/persons/reviewers.xml", "xl/_rels/workbook.xml.rels", "person", "person", people)
    for sheet, address, key in [(1,"B2",10), (2,"AA60",20)]:
        path = f"xl/comments/comment{sheet}.xml"
        original = ET.fromstring(parts[path])
        comments = ET.Element(original.tag, nsmap={None:ET.QName(original).namespace, "xr":XR, "mc":MC})
        comments.set("{%s}Ignorable" % MC, "xr")
        comments.extend(original)
        placeholder = comments.find('.//{*}comment[@ref="%s"]' % address)
        placeholder.set("{%s}uid" % XR, guid(key))
        authors = comments.find("{*}authors")
        authors[int(placeholder.get("authorId"))].text = "tc="+guid(key)
        placeholder.find(".//{*}t").text = "Legacy preview"
        parts[path] = ET.tostring(comments, encoding="utf-8")

        messages = ET.Element("ThreadedComments", nsmap={None:NS})
        if sheet == 1:
            # Nested reply deliberately first. Both replies inherit their cell.
            deep = ET.SubElement(messages, "threadedComment", id=guid(12), parentId=guid(11), personId=guid(3))
            ET.SubElement(deep, "text").text = " Third\nline "
        first = ET.SubElement(messages, "threadedComment", id=guid(key), personId=guid(1),
                              ref=address, dT="2026-11-09T09:10:11.123Z", done="1" if sheet == 1 else "0")
        ET.SubElement(first, "text").text = "See @赵 & <check>" if sheet == 1 else "Other tab"
        if sheet == 1:
            ET.SubElement(ET.SubElement(first,"mentions"), "mention", mentionpersonId=guid(2),
                          mentionId=guid(31), startIndex="4", length="2")
            reply = ET.SubElement(messages, "threadedComment", id=guid(11), parentId=guid(10), personId=guid(2))
            ET.SubElement(reply, "text").text = "已审核"
        add(f"xl/threadedComments/chain{sheet}.xml", f"xl/worksheets/_rels/sheet{sheet}.xml.rels",
            "threadedComment", "threadedcomments", messages)
    parts["[Content_Types].xml"] = ET.tostring(types)
    with ZipFile(FIXTURES/"threads.xlsx","w") as out:
        for name, data in parts.items():
            item = ZipInfo(name)
            item.create_system = 0
            out.writestr(item, data, compress_type=ZIP_DEFLATED)


if __name__ == "__main__":
    build()
