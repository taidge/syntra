"""Check ownership and references in the Office verification corpus.

This tests the fixture contracts (including unique ownership of embedded
workbooks and paired Word ranges), not every legal way of sharing a part.
"""
from collections import Counter
from io import BytesIO
import posixpath
from zipfile import ZipFile

from lxml import etree as ET
from openpyxl.utils.cell import coordinate_to_tuple

REL = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
STRICT_REL = "{http://purl.oclc.org/ooxml/officeDocument/relationships}"
R, STRICT_R = REL+"id", STRICT_REL+"id"


TYPES = {"footnotes": ".footnotes+xml", "endnotes": ".endnotes+xml",
         "comments": ".comments+xml", "chart": ".chart+xml", "package": ".spreadsheetml.sheet",
         "vmlDrawing": ".vmlDrawing", "person": ".ms-excel.person+xml",
         "threadedComment": ".ms-excel.threadedcomments+xml"}


class Package:
    def __init__(self, archive):
        self.archive = archive
        self.paths = set(archive.namelist())
        self.used = set()
        self.owners = {}
        self.targets = {}
        self.note_images = {}
        self.defaults = {}
        self.overrides = {}
        for node in self.xml("[Content_Types].xml"):
            if "PartName" in node.attrib:
                self.overrides[node.get("PartName").lstrip("/")] = node.get("ContentType")
            else:
                self.defaults[node.get("Extension")] = node.get("ContentType")

    def xml(self, path):
        return ET.fromstring(self.archive.read(path), ET.XMLParser(resolve_entities=False, no_network=True))

    def links(self, owner):
        if owner not in self.targets:
            parent, name = posixpath.split(owner)
            path = posixpath.join(parent, "_rels", name + ".rels")
            nodes = list(self.xml(path)) if path in self.paths else []
            self.targets[owner] = {node.get("Id"): node for node in nodes}
            assert len(nodes) == len(self.targets[owner]), ("duplicate-id", owner)
        return self.targets[owner]

    def follow(self, owner, node, kind):
        rid = node.get(R) or node.get(STRICT_R)
        return self.resolve(owner, rid, kind)

    def resolve(self, owner, rid, kind):
        rel = self.links(owner).get(rid)
        assert rel is not None and rel.get("Type").endswith("/"+kind), ("link-type", owner, rid, kind)
        assert rel.get("TargetMode", "Internal") == "Internal", ("external-link", owner, rid)
        path = posixpath.normpath(posixpath.join(posixpath.dirname(owner), rel.get("Target"))).lstrip("/")
        assert path in self.paths, ("missing-target", owner, rid, path)
        mime = self.overrides.get(path, self.defaults.get(posixpath.splitext(path)[1][1:]))
        if kind == "image":
            # One binary can serve many pictures in different stories.
            assert mime and mime.startswith("image/"), ("part-type", path, mime)
            return path
        assert path not in self.used, ("shared-target", owner, rid, path)
        self.used.add(path)
        if kind in TYPES:
            assert mime and mime.endswith(TYPES[kind]), ("part-type", path, mime)
            self.owners[path] = [owner, rid, kind]
        return path

    def implicit(self, owner, kind):
        return [self.resolve(owner, rid, kind) for rid, rel in self.links(owner).items()
                if rel.get("Type").endswith("/"+kind)]

    def charts(self, owner, node):
        self.links(owner)
        count = 0
        for ref in node.findall(".//{*}chart"):
            path = self.follow(owner, ref, "chart")
            self.links(path)
            chart = self.xml(path)
            assert ET.QName(chart).localname == "chartSpace" and chart.find("{*}chart") is not None, ("chart-root", path)
            for data in chart.findall("{*}externalData"):
                target = self.follow(path, data, "package")
                with ZipFile(BytesIO(self.archive.read(target))) as embedded:
                    book = Package(embedded)
                    main, = book.implicit("", "officeDocument")
                    assert book.sheets(main), ("empty-embedding", target)
            count += 1
        return count

    def sheets(self, main):
        return [self.follow(main, node, "worksheet") for node in self.xml(main).findall("{*}sheets/{*}sheet")]

    def word(self, main):
        document = self.xml(main)
        ns = "{"+ET.QName(document).namespace+"}"
        for tag in ("footnote", "endnote"):
            refs = [n.get(ns+"id") for n in document.iter(ns+tag+"Reference")]
            parts = self.implicit(main, tag+"s")
            assert len(parts) == int(bool(refs)), ("note-owner", main, tag)
            if not parts:
                continue
            story = parts[0]
            root = self.xml(story)
            assert root.tag == ns+tag+"s", ("note-root", story)
            ids = [n.get(ns+"id") for n in root.findall(ns+tag) if n.get(ns+"type", "normal") == "normal"]
            assert None not in ids and len(set(ids)) == len(ids) and Counter(ids) == Counter(refs), ("note-ids", story)
            for blip in root.findall(".//{*}blip"):
                rid = blip.get(REL+"embed") or blip.get(STRICT_REL+"embed")
                path = self.resolve(story, rid, "image")
                self.note_images.setdefault(story, {})[rid] = path
        texts = self.implicit(main, "comments")
        assert len(texts) <= 1, ("multiple-comments", main)
        ids = [node.get(ns+"id") for part in texts for node in self.xml(part).findall(ns+"comment")]
        assert len(set(ids)) == len(ids) and None not in ids, ("duplicate-comment", main)
        marks = {key: {} for key in ("commentRangeStart", "commentRangeEnd", "commentReference")}
        for index, node in enumerate(document.iter()):
            kind = ET.QName(node).localname
            if kind in marks:
                cid = node.get(ns+"id")
                assert cid not in marks[kind], ("duplicate-mark", main, kind, cid)
                marks[kind][cid] = index
        assert all(points.keys() == set(ids) for points in marks.values()), ("word-ids", main)
        for cid in ids:
            assert marks["commentRangeStart"][cid] < marks["commentRangeEnd"][cid] < marks["commentReference"][cid], ("word-order", main, cid)
        return len(ids)

    def notes(self, sheet, root):
        addresses = set()
        parts = self.implicit(sheet, "comments")
        assert len(parts) <= 1, ("multiple-comments", sheet)
        for part in parts:
            data = self.xml(part)
            authors = data.findall("{*}authors/{*}author")
            for note in data.findall("{*}commentList/{*}comment"):
                ref = note.get("ref")
                assert 0 <= int(note.get("authorId")) < len(authors), ("note-author", part, ref)
                row, col = coordinate_to_tuple(ref)
                assert 1 <= row <= 1048576 and 1 <= col <= 16384, ("note-coordinate", part, ref)
                assert (row-1,col-1) not in addresses, ("duplicate-note", part, ref)
                addresses.add((row-1,col-1))
        shapes = []
        for link in root.findall("{*}legacyDrawing"):
            drawing = self.xml(self.follow(sheet, link, "vmlDrawing"))
            for item in drawing.findall('.//{*}ClientData[@ObjectType="Note"]'):
                shapes.append((int(item.findtext("{*}Row")), int(item.findtext("{*}Column"))))
        assert Counter(shapes) == Counter(addresses), ("note-shapes", sheet)
        return len(addresses)

    def inspect(self):
        main, = self.implicit("", "officeDocument")
        root = self.xml(main)
        kind = ET.QName(root).localname
        charts = comments = 0
        if kind == "document":
            comments = self.word(main)
            charts = self.charts(main, root)
        elif kind == "workbook":
            people = self.implicit(main, "person")
            threads = []
            for sheet in self.sheets(main):
                parts = self.implicit(sheet, "threadedComment")
                assert len(parts) <= 1, ("multiple-threads", sheet)
                threads.extend(parts)
                worksheet = self.xml(sheet)
                comments += self.notes(sheet, worksheet)
                for ref in worksheet.findall("{*}drawing"):
                    drawing = self.follow(sheet, ref, "drawing")
                    charts += self.charts(drawing, self.xml(drawing))
            assert len(people) == int(bool(threads)), ("thread-people", main)
        else:
            assert kind == "presentation", kind
            for ref in root.findall("{*}sldIdLst/{*}sldId"):
                slide = self.follow(main, ref, "slide")
                charts += self.charts(slide, self.xml(slide))
        claimed = {(owner, rid) for owner, rid, _ in self.owners.values()}
        for owner, refs in self.targets.items():
            for rid, rel in refs.items():
                role = rel.get("Type").rsplit("/", 1)[-1]
                if role in TYPES:
                    assert (owner, rid) in claimed, ("unused-link", owner, rid)
        for path, mime in self.overrides.items():
            if mime.endswith(tuple(TYPES[k] for k in ("comments", "chart", "person", "threadedComment", "footnotes", "endnotes"))):
                assert path in self.owners, ("unclaimed-part", path)
        for path in self.paths:
            if path.startswith("ppt/embeddings/") and path.endswith(".xlsx"):
                assert path in self.owners, ("unclaimed-workbook", path)
        return dict(charts=charts, comments=comments, owners=self.owners, note_images=self.note_images)


def inspect(path):
    with ZipFile(path) as archive:
        return Package(archive).inspect()


# Change one reference at a time while keeping the member and XML readable.
# A different validation failure does not count as detecting the intended error.
CONTROLS = {
    "note-id": ("citations-edited.docx", "word/endnotes.xml", '<w:endnote w:id="1"', '<w:endnote w:id="2"', "note-ids"),
    "note-image": ("citations-edited.docx", "word/footnotes.xml", 'r:embed="rId10"', 'r:embed="rIdHyperlink1"', "link-type"),
    "note-target": ("citations-edited.docx", "word/_rels/endnotes.xml.rels", "media/image2.png", "media/absent.png", "missing-target"),
    "note-media-type": ("citations-edited.docx", "word/_rels/footnotes.xml.rels", "media/image1.png", "document.xml", "part-type"),
    "range": ("review-edges.docx", "word/document.xml", 'commentRangeStart w:id="41"', 'commentRangeStart w:id="43"', "word-ids"),
    "reference": ("review-edges.docx", "word/document.xml", 'commentReference w:id="42"', 'commentReference w:id="41"', "duplicate-mark"),
    "body": ("review-edges.docx", "word/feedback.xml", 'w:id="42"', 'w:id="41"', "duplicate-comment"),
    "author": ("notes-edited.xlsx", "xl/comments1.xml", 'authorId="1"', 'authorId="2"', "note-author"),
    "duplicate": ("notes-edited.xlsx", "xl/comments1.xml", 'ref="AB61"', 'ref="C3"', "duplicate-note"),
    "shape": ("notes-edited.xlsx", "xl/drawings/notes1.vml", "<x:Row>60<", "<x:Row>59<", "note-shapes"),
    "sheet": ("notes-edited.xlsx", "xl/worksheets/_rels/sheet2.xml.rels", "../comments2.xml", "../comments1.xml", "shared-target"),
    "thread": ("threads-edited.xlsx", "xl/worksheets/_rels/sheet2.xml.rels", "../threadedComments/comments2.xml", "../threadedComments/comments1.xml", "shared-target"),
    "person": ("threads-edited.xlsx", "xl/_rels/workbook.xml.rels", "relationships/person", "relationships/image", "thread-people"),
    "drawing": ("drawing-areas-edited.xlsx", "xl/drawings/drawing1.xml", 'r:id="rIdChart1"', 'r:id="absent"', "link-type"),
    "chart": ("media-turns-edited.pptx", "ppt/slides/_rels/slide1.xml.rels", "../charts/chart2.xml", "../charts/chart1.xml", "shared-target"),
    "workbook": ("media-turns-edited.pptx", "ppt/charts/_rels/chart2.xml.rels", "chart2.xlsx", "chart1.xlsx", "shared-target"),
    "unused": ("media-turns-edited.pptx", "ppt/charts/chart1.xml", '<c:externalData r:id="rIdWorkbook"><c:autoUpdate val="0"/></c:externalData>', "", "unused-link"),
    "kind": ("media-turns-edited.pptx", "ppt/charts/_rels/chart1.xml.rels", "relationships/package", "relationships/image", "link-type"),
}


def change_xml(source, member, old, new):
    data = BytesIO()
    with ZipFile(source) as original, ZipFile(data, "w") as copy:
        assert member in original.namelist()
        for part in original.namelist():
            content = original.read(part)
            if part == member:
                assert content.count(old.encode()) == 1, (member, old)
                content = content.replace(old.encode(), new.encode())
                ET.fromstring(content)
            copy.writestr(part, content)
    return data


def check(files):
    results = {}
    for name, path in files.items():
        item = inspect(path)
        if item["owners"]:
            results[name] = item
    controls = {}
    for key, (name, member, old, new, expected) in CONTROLS.items():
        data = change_xml(files[name], member, old, new)
        try:
            inspect(data)
        except AssertionError as error:
            reason, *where = error.args[0]
            assert reason == expected, (key, reason, where)
            controls[key] = dict(source=name, part=member, reason=reason, location=where)
        else:
            raise AssertionError("Accepted broken cross-part link: " + key)
    return dict(files=results, controls=controls)


# The Rust transformation rewrites XML spelling. Verify the entire logical
# document independently with expanded names, including whitespace and media.
PREFIXES = ("a", "w", "p")


def moved_error(error):
    path = error["location"]
    for prefix in PREFIXES:
        path = path.replace(f"/{prefix}:", f"/alt{prefix}:")
    return dict(error, part="/"+moved(error["part"].lstrip("/")), location=path)


def moved(part):
    if part in ("[Content_Types].xml", "_rels/.rels"):
        return part
    return "repacked/" + part.replace(".xml", ".moved.xml")


def compare_repacked(source, variant):
    counts = dict(parts=0, relationships=0, references=0, binary=0)
    namespaces = tuple(attr.removesuffix("id") for attr in (R, STRICT_R))
    with ZipFile(source) as before, ZipFile(variant) as after:
        assert after.namelist() == [moved(p) for p in reversed(before.namelist())], source
        for part in before.namelist():
            counts["parts"] += 1
            old, new = before.read(part), after.read(moved(part))
            if not part.endswith((".xml", ".rels")):
                assert old == new, (source, part)
                counts["binary"] += 1
                continue
            parser = ET.XMLParser(resolve_entities=False, no_network=True)
            original, transformed = (ET.fromstring(data, parser) for data in (old, new))
            for a, b in zip(original.iter(), transformed.iter(), strict=True):
                assert (a.tag, a.text, a.tail) == (b.tag, b.text, b.tail), ("text", part, a.tag)
                if a.prefix in PREFIXES:
                    assert b.prefix == "alt" + a.prefix, (source, part, a.tag)
                attrs = dict(a.attrib)
                if part == "[Content_Types].xml" and "PartName" in attrs:
                    attrs["PartName"] = "/" + moved(attrs["PartName"].lstrip("/"))
                if part.endswith(".rels") and "Id" in attrs:
                    counts["relationships"] += 1
                    attrs["Id"] = "key_" + attrs["Id"]
                    if attrs.get("TargetMode") != "External":
                        target = attrs["Target"]
                        if target.startswith("/"):
                            attrs["Target"] = "/" + moved(target[1:])
                        elif part == "_rels/.rels":
                            attrs["Target"] = moved(target)
                        else:
                            attrs["Target"] = target.replace(".xml", ".moved.xml")
                for key, value in attrs.items():
                    if not value or not key.startswith(namespaces):
                        continue
                    assert ET.QName(key).localname in ("id", "embed", "link"), (source, part, key)
                    attrs[key] = "key_" + value
                    counts["references"] += 1
                assert attrs == dict(b.attrib), ("attributes", part, a.tag, attrs, b.attrib)
    return counts


def repacked_controls(fixtures, variants):
    detected = {}
    for ext, part, old, new, reason in [
        ("docx", "word/document.xml", "Strict 原文", "Strict  原文", "text"),
        ("xlsx", "xl/worksheets/sheet1.xml", "A1*3", "A1*4", "text"),
        ("pptx", "ppt/presentation.xml", '"key_slide"', '"key_slideMaster"', "attributes"),
    ]:
        name = "strict." + ext
        bad = change_xml(variants/name, moved(part), old, new)
        try:
            compare_repacked(fixtures/name, bad)
        except AssertionError as error:
            assert error.args[0][:2] == (reason, part), error
            detected[name] = dict(part=part, reason=reason, element=error.args[0][2])
        else:
            raise AssertionError("Accepted corrupted repacked " + name)
    return detected
