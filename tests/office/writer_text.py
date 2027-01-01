"""Re-parse F02 downloads with readers independent of both Rust and the browser."""
from hashlib import sha256

from lxml import html
from markdown_it import MarkdownIt

LABEL = "中文 [a] | <b> & *v*"
URL = "https://example.org/a(b)?id=1&view=2"
MAIL = "mailto:writer@example.org"
SAMPLE = "1. **literal** [x](file:x) <em> &amp; \\"
CODE = "left\n```\n\n<b>right</b>\n"
ROWS = [f"row{i}" for i in range(1, 100)]
TEXT = "\n".join([
    "AlphaBeta", "Gamma", "NorthEast\tSouth", "West", "1.\tParentChild", "  1.\tSibling", "2.\tNext",
    "  1.\tLeaf", "3.\tLast", "End", SAMPLE, f"{LABEL} <{URL}>", "leftright", "no target",
    *(f"{i}. {row}" for i, row in enumerate(ROWS, 1)), "100. hundred", "  1. child",
    "    1. grandchild", "- outer", f"  - mail <{MAIL}>", "first", "second", CODE, CODE,
])


def check_tree(source, markdown):
    markup = MarkdownIt("commonmark").render(source) if markdown else source
    doc = html.document_fromstring(markup)
    assert doc.xpath("//title/text()|//h1/text()") == ["Notes <draft> & #"]
    body, = doc.xpath("//body")
    assert [p.text_content() for p in body.findall("p")] == [
        "AlphaBeta", "Gamma", "End", SAMPLE, LABEL, "leftright", "no target",
    ]
    assert not doc.xpath('//script|//img|//*[@onclick or @title="bad" or contains(@style,"background:url(")]')
    assert body.xpath("p/strong/text()") == ["left"] and body.xpath("p/em/text()") == ["right"]
    assert [(a.text_content(), a.get("href")) for a in body.iter("a")] == [(LABEL, URL), ("mail", MAIL)]
    first, second = body.findall("table")
    assert [[p.text_content() for p in td.findall("p")] for td in first.iter("td")] == [
        ["NorthEast"], ["South", "West"],
    ]
    parent, numbered = body.findall("ol")

    def item(li):
        own = "".join(leaf for leaf in li.xpath(".//text()")
                      if leaf.getparent().xpath("ancestor-or-self::li[1]")[0] == li)
        return own.strip(), [item(child) for child in li.findall("ol/li")]

    assert list(map(item, parent.findall("li"))) == [
        ("ParentChild", [("Sibling", [])]), ("Next", [("Leaf", [])]), ("Last", []),
    ]
    assert list(map(item, numbered.findall("li"))) == [
        *((row, []) for row in ROWS), ("hundred", [("child", [("grandchild", [])])]),
    ]
    cell, = second.xpath('.//td[@colspan="2"]')
    assert cell.xpath("ul/li/ul/li/a/text()") == ["mail"]
    assert cell.xpath("blockquote/p/text()") == ["first", "second"]
    for container in cell, body:
        assert container.xpath('pre/code[@class="language-txt"]/text()') == [CODE]


def verify(office, report, files):
    names = {"review-boundaries.docx", "final.html", "final.md", "final.txt"}
    assert report["hashes"] == {name: sha256(files[name]).hexdigest() for name in names}
    assert files["review-boundaries.docx"] == (office/"review-boundaries.docx").read_bytes()
    assert files["final.txt"] == TEXT.encode()
    for ext in "html", "md":
        check_tree(files["final." + ext].decode(), ext == "md")
    return names
