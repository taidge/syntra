"""Read the edited Transitional indents without consulting the Syntra model."""
from io import BytesIO

from docx import Document
from docx.oxml.ns import qn


def check(data):
    document = Document(BytesIO(data))
    # The two control paragraphs have empty w:ind elements in the Strict
    # source and no inherited indent. An omitted property is not a reset.
    assert not document.styles.element.xpath(".//w:ind")
    paragraphs = document.paragraphs
    assert [p.text for p in paragraphs] == [
        "BaseL", "BaseR", "LeadL", "LeadREdit", "TailR", "TailL", "Zero", "First"]
    lead = dict(left="1080", right="240", leftChars="250")
    tail = dict(left="360", right="1440", rightChars="125")
    expected = [{}, {}, lead, lead, tail, tail,
                dict(left="900", leftChars="0", rightChars="-50"),
                dict(leftChars="300", rightChars="100", hangingChars="75")]
    for i, (paragraph, attrs) in enumerate(zip(paragraphs, expected, strict=True)):
        props = paragraph._p.pPr
        direction = props.find(qn("w:bidi"))
        assert direction is not None
        assert (direction.get(qn("w:val"), "1") in ("true", "1")) == (i in (1, 3, 4, 6, 7))
        assert paragraph.alignment == (2 if i in (4, 5) else 0)
        indents = props.findall(qn("w:ind"))
        assert len(indents) == int(bool(attrs)), paragraph.text
        if attrs:
            assert dict(indents[0].attrib) == {qn("w:"+k):v for k,v in attrs.items()}, paragraph.text
