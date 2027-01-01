"""Independent physical drawing, relationship and rendered color checks."""
from hashlib import sha256
from io import BytesIO
from pathlib import Path
from xml.etree import ElementTree as ET
from zipfile import ZipFile
import pymupdf

SOURCE = Path(__file__).with_name("fixtures")/"writer-pictures.docx"
NS = "http://schemas.openxmlformats.org/"
W = "{"+NS+"wordprocessingml/2006/main}"
WP = "{"+NS+"drawingml/2006/wordprocessingDrawing}"
A = "{"+NS+"drawingml/2006/main}"
R = "{"+NS+"officeDocument/2006/relationships}"
NAMES = ("Inline","Floating")
LINKS = ["https://example.org/"+name+"?a=1&b=2" for name in NAMES]


def check_docx(data,edited):
    with ZipFile(SOURCE) as original, ZipFile(BytesIO(data)) as doc:
        root = ET.fromstring(doc.read("word/document.xml"))
        rels = {r.get("Id"):r for r in ET.fromstring(doc.read("word/_rels/document.xml.rels"))}
        def relation(node,field,kind):
            key = node.get(R+field)
            assert key in rels
            r = rels[key]
            assert r.get("Type") == R[1:-1]+"/"+kind
            assert (r.get("TargetMode")=="External") == (kind=="hyperlink")
            return r.get("Target")
        stream, frames = [], []
        for p in root.findall(W+"body/"+W+"p"):
            tokens = []
            for e in p.iter():
                if e.tag==W+"t":
                    tokens.append(e.text)
                elif e.tag==W+"pageBreakBefore" or e.tag==W+"br" and e.get(W+"type")=="page":
                    stream.append("page")
                elif e.tag==W+"drawing":
                    frame, = e
                    frames.append(frame)
                    tokens.append(frame.tag)
            if tokens:
                stream.append(tokens)
        assert stream==[["LeftText",WP+"inline","RightText!" if edited else "RightText"],
                        "page",["AnchorTop",WP+"anchor"]], stream
        assert len(frames)==2
        for i,(name,frame) in enumerate(zip(NAMES,frames)):
            prop = frame.find(WP+"docPr")
            assert prop.get("descr")==name
            assert relation(prop.find(A+"hlinkClick"),"id","hyperlink")==LINKS[i]
            extent = frame.find(WP+"extent")
            assert (extent.get("cx"),extent.get("cy"))==("952500","1066800")
            crop, = frame.iter(A+"srcRect")
            assert [int(crop.get(k)) for k in "ltrb"]==[[20000,10000,30000,20000],[30000,20000,20000,10000]][i]
            blip, = frame.iter(A+"blip")
            target = relation(blip,"embed","image")
            assert "word/"+target in doc.namelist()
            assert sha256(doc.read("word/"+target)).digest()==sha256(original.read("word/media/"+name+".png")).digest()
        anchor=frames[1]
        assert [anchor.get(k) for k in ("relativeHeight","behindDoc","allowOverlap","layoutInCell")]==["42","0","1","1"]
        assert [int(anchor.get("dist"+k)) for k in "LTRB"]==[9525,19050,28575,38100]
        assert anchor.find(WP+"wrapNone") is not None
        for axis,origin,offset in [("H","column","1371600"),("V","paragraph","457200")]:
            pos=anchor.find(WP+"position"+axis)
            assert pos.get("relativeFrom")==origin and pos.findtext(WP+"posOffset")==offset


def check_pdf(data,edited=True):
    boxes=[]
    with pymupdf.open(stream=data,filetype="pdf") as pdf:
        assert len(pdf)==2
        for i,page in enumerate(pdf):
            words=page.get_text("words")
            link,=page.get_links()
            assert link.get("uri")==LINKS[i]
            frame=link["from"]
            assert abs(frame.width-75)<1.5 and abs(frame.height-84)<1.5,frame
            if i:
                assert [w[4] for w in words]==["AnchorTop"]
                assert abs(frame.x0-144)<1.5 and abs(frame.y0-72)<1.5,frame
            else:
                assert [w[4] for w in words]==["LeftText","RightText!" if edited else "RightText"], words
                assert words[0][2]<=frame.x0+2 and words[1][0]>=frame.x1-2
                assert all(abs(w[3]-frame.y1)<8 for w in words)
            # Check both sides of each crop edge and each internal color transition.
            pix=page.get_pixmap(matrix=pymupdf.Matrix(2,2),annots=False)
            def pixel(u,v):
                return pix.pixel(round(2*(frame.x0+u*frame.width)),round(2*(frame.y0+v*frame.height)))
            for x in (.05,.45,.55,.95):
                for y in (.05,.45,.55,.95):
                    rgb=pixel(x,y)
                    expected=[(240,40,40),(0,180,60),(0,80,240),(240,200,0)][((x>.5)+2*(y>.5))^i]
                    assert max(abs(a-b) for a,b in zip(rgb,expected))<24,(i,x,y,rgb,frame)
            for x,y in ((-.05,.5),(1.05,.5),(.5,-.05),(.5,1.05)):
                assert min(pixel(x,y))>230,(i,x,y,pixel(x,y))
            boxes.append([round(v,2) for v in frame])
    return dict(pages=2,link_rects=boxes)


def verify(files):
    assert files[SOURCE.name]==SOURCE.read_bytes()
    check_docx(files["pictures-edited.docx"],True)
    return check_pdf(files["pictures-reopened.pdf"])
