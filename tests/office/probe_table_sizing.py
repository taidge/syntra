"""Check DOCX grid widths, explicit sizes and the containing cell used for percentages."""
from io import BytesIO
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from probe_body_lines import W, note_document, note_paragraph
from print_probes import compare


def source():
    def table(label, grid, width="", layout="fixed", nested=""):
        props = f'<w:tblLayout w:type="{layout}"/>'
        if width:
            kind, value = width
            props = f'<w:tblW w:type="{kind}" w:w="{value}"/>' + props
        cols = "".join(f'<w:gridCol w:w="{n}"/>' if n else '<w:gridCol/>' for n in grid)
        row = ""
        for i in range(len(grid)):
            name = label+str(i+1)
            row += ('<w:tc>'+nested+'<w:p><w:pPr><w:spacing w:before="0" w:after="0"/>'
                    '<w:jc w:val="right"/></w:pPr><w:r><w:t>'+name+'</w:t></w:r></w:p></w:tc>')
        return f'<w:tbl><w:tblPr>{props}</w:tblPr><w:tblGrid>{cols}</w:tblGrid><w:tr>{row}</w:tr></w:tbl>'

    # The body is 360pt wide. The two columns have a 1:2 ratio.
    rows = [table("Grid",[1200,2400]), table("Fixed",[1200,2400],("dxa",4800)),
            table("Pct",[1200,2400],("pct",3750)),
            table("Outer",[2400],("dxa",6000),nested=table("Inner",[1800],("pct",2500))),
            table("Part",[1200,0],("dxa",4200)),
            table("Fit",[3000],("dxa",3600),"autofit")]
    return note_document(note_paragraph("Lead")+"<w:p/>".join(rows)+note_paragraph("End",1),
                         [(1,"Footer")])


def check_docx(data, *, reopened, edited=False):
    with ZipFile(BytesIO(data)) as z:
        doc = ET.fromstring(z.read("word/document.xml"))
    lead = doc.find(W+"body/"+W+"p")
    assert "".join(lead.itertext()).strip()==("Lead!" if edited else "Lead"), "edit"
    actual = []
    for table in doc.iter(W+"tbl"):
        props = table.find(W+"tblPr")
        width = props.find(W+"tblW")
        grid = [int(c.get(W+"w","0")) for c in table.findall(W+"tblGrid/"+W+"gridCol")]
        layout = props.find(W+"tblLayout")
        actual.append((None if width is None else (width.get(W+"type"),int(width.get(W+"w"))),
                       None if layout is None else layout.get(W+"type"),grid))
    assert actual == [
        (None,"fixed",[1200,2400]), (("dxa",4800),"fixed",[1200,2400]),
        (("pct",3750),"fixed",[1200,2400]), (("dxa",6000),"fixed",[2400]),
        (("pct",2500),"fixed",[1800]), (("dxa",4200),"fixed",[1200,3000 if reopened else 0]),
        (("dxa",3600),"autofit",[3000]),
    ], "table sizing"


# Right edges in points, measured from the paper origin after 5.4pt cell padding.
EDGES = dict(Grid1=90.6, Grid2=210.6, Fixed1=110.6, Fixed2=270.6, Pct1=120.6,
             Pct2=300.6, Outer1=330.6, Inner1=180.6, Part1=90.6, Part2=240.6, Fit1=210.6)


def check_editor(sizes):
    expected = [[60,120],[80,160],[90,180],[300],[144.6],[60,150],[180]]
    for i,(table,cols) in enumerate(zip(sizes,expected,strict=True)):
        assert table["layout"]==("auto" if i==6 else "fixed"), (i,table)
        assert abs(table["width"]-sum(cols))<1, (i,table)
        assert all(abs(x-y)<1 for x,y in zip(table["columns"],cols,strict=True)), (i,table)


def check_pdf(data, *, native=False, edited=False):
    import pymupdf
    with pymupdf.open(stream=data,filetype="pdf") as pdf:
        words = [w for page in pdf for w in page.get_text("words")]
        assert len(pdf)==1, "table page"
        assert any(w[4]==("Lead!" if edited else "Lead") for w in words), "edit"
        assert any("Footer" in w[4] for w in words), "footnote"
        edges = {}
        for name in EDGES:
            hits = [w[2] for w in words if w[4]==name]
            edges[name] = round(hits[0],2) if len(hits)==1 else None
        differences = [k for k,x in EDGES.items() if edges[k] is None or abs(edges[k]-x)>1.1]
        assert native or not differences, ("table edges",differences,edges)
        return dict(anchors_pt=edges,differences=differences)


def measure(name,path,native=False):
    return check_pdf(path.read_bytes(),native=native)


def damage(name,pdf):
    page = pdf[0]
    hit, = page.search_for(name)
    page.add_redact_annot(hit+(1,1,-1,-1))
    page.apply_redactions()
    page.insert_text((hit.x0-15,hit.y1-2),name,fontsize=10)


def check_failure(name,path,error):
    assert error.args[0][:2]==("table edges",[name]), (path,error)


if __name__=="__main__":
    compare(["table-sizing"],lambda _: source(),lambda p:check_docx(p.read_bytes(),reopened=p.parent.name=="syntra"),measure,
            controls=(dict.fromkeys(["Fixed2","Inner1","Part1"],"table-sizing"),damage,check_failure))
