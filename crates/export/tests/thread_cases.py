"""Independent worksheet, author, reply and mention checks for threads.xlsx."""
import posixpath
import xml.etree.ElementTree as ET

NS = "{http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments}"
REL = "http://schemas.microsoft.com/office/2017/10/relationships/"
UID = "{http://schemas.microsoft.com/office/spreadsheetml/2014/revision}uid"
WHEN = "2026-11-09T09:10:11.123Z"
TEXT = {10: "See @赵 & <check>", 11: "已审核", 12: " Third\nline ", 20: "Other tab"}
PEOPLE = {1: "Lee", 2: "赵", 3: "Lee"}
MODES = ("threads", "threads-edited", "threads-direct")


def guid(n):
    return "{ABCDEF00-1111-4222-8333-%012d}" % n


def related(parts, owner, kind):
    folder, name = posixpath.split(owner)
    links = ET.fromstring(parts[posixpath.join(folder, "_rels", name + ".rels")])
    prefix = ("http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
              if kind == "comments" else REL)
    matches = [r for r in links if r.get("Type") == prefix + kind]
    assert len(matches) == 1 and matches[0].get("TargetMode", "Internal") == "Internal"
    path = posixpath.normpath(posixpath.join(folder, matches[0].get("Target"))).lstrip("/")
    assert path in parts, path
    return ET.fromstring(parts[path])


def check(parts, mode, consumer=False):
    assert mode in MODES
    users = related(parts, "xl/workbook.xml", "person")
    assert users.tag == NS+"personList" and len(users) == 3
    assert {p.get("id"): p.attrib for p in users.findall(NS+"person")} == {
        guid(i): dict(id=guid(i), displayName=name, providerId="None", userId=f"user-{i}")
        for i, name in PEOPLE.items()}
    missing = []
    for index, anchor, ids in [(1, "B2" if mode == "threads" else "B3", [10,11,12]), (2, "AA60", [20])]:
        sheet = f"xl/worksheets/sheet{index}.xml"
        data = related(parts, sheet, "threadedComment")
        assert data.tag == NS+"ThreadedComments"
        messages = {m.get("id"): m for m in data.findall(NS+"threadedComment")}
        assert len(data) == len(messages) and messages.keys() <= {guid(i) for i in ids}
        if not consumer:
            comments = related(parts, sheet, "comments")
            root = guid(ids[0])
            notes = [n for n in comments.findall("{*}commentList/{*}comment") if n.get(UID) == root]
            assert len(notes) == 1 and notes[0].get("ref") == anchor
            authors = comments.find("{*}authors")
            author = int(notes[0].get("authorId"))
            assert 0 <= author < len(authors) and authors[author].text == "tc="+root
            preview = "Legacy preview" if mode == "threads" else "\n\n".join(TEXT[i] for i in ids)
            assert notes[0].findtext("{*}text/{*}t") == preview
        for key in ids:
            if key == 12 and consumer and mode != "threads-direct" and guid(key) not in messages:
                missing.append("nested_reply")
                continue
            assert guid(key) in messages, (mode, key)
            m = messages[guid(key)]
            parent = {11: 10, 12: 10 if mode == "threads-direct" else 11}.get(key)
            assert m.get("parentId") == (guid(parent) if parent else None)
            assert m.get("personId") == guid({11:2, 12:3}.get(key, 1))
            assert m.get("ref") == (None if mode == "threads" and parent and not consumer else anchor)
            assert m.get("dT") == (None if parent else WHEN)
            expected = {10: ("1","true"), 20: ("0","false",None) if consumer else ("0","false")}
            assert m.get("done") in expected.get(key, (None,))
            assert m.findtext(NS+"text") == TEXT[key]
            mentions = [v.attrib for v in m.findall(NS+"mentions/"+NS+"mention")]
            if consumer and key == 10 and not mentions:
                missing.append("mention")
            else:
                assert mentions == ([dict(mentionpersonId=guid(2), mentionId=guid(31),
                                          startIndex="4", length="2")] if key == 10 else [])
    return missing
