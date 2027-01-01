"""Compare DrawingML placement with the actual ink, links and lines in each PDF."""
from io import BytesIO
from pathlib import Path
from xml.etree import ElementTree as ET
from zipfile import ZipFile
import pymupdf
from writer_pictures import W, WP, A, R, LINKS

SOURCE = Path(__file__).with_name("fixtures")/"writer-anchors.docx"
PAGES = ["Paper","Content","Simple","Square","Tight","Through","TopBottom","Layers"]
PAGES += ["InOdd","InEven","OutOdd","OutEven","GutterOdd","GutterEven","EdgeOdd","EdgeEven"]
SHAPES = PAGES[:7]+["Front","Back"]+PAGES[8:]
POSITIONS = [(178.5,138),(327,228),(96,90),*(4*[(54,None)]),(120,120),
             (54,36),(327,228),(327,228),(54,36),(18,6),(408,324),(408,324),(18,6)]


def check_docx(data,edited):
    with ZipFile(BytesIO(data)) as doc, ZipFile(SOURCE) as original:
        root = ET.fromstring(doc.read("word/document.xml"))
        rels = {e.get("Id"):e for e in ET.fromstring(doc.read("word/_rels/document.xml.rels"))}
        titles, groups, breaks = [], [], 0
        for p in root.findall(W+"body/"+W+"p"):
            if p.find(W+"pPr/"+W+"pageBreakBefore") is not None:
                breaks += 1
            breaks += sum(b.get(W+"type")=="page" for b in p.iter(W+"br"))
            words = [t.text for t in p.iter(W+"t") if t.text]
            if not words:
                continue
            assert breaks == len(groups)
            if len(titles)==len(groups):
                assert not list(p.iter(W+"drawing"))
                titles.append("".join(words))
            else:
                assert words==["Row"+str(i) for i in range(9)]
                groups.append(list(p.iter(WP+"anchor")))
        assert titles==[name+"Title"+("!" if edited and i==0 else "") for i,name in enumerate(PAGES)]
        assert list(map(len,groups))==[1]*7+[2]+[1]*8
        anchors = [a for group in groups for a in group]
        ids = set()
        for i,a in enumerate(anchors):
            prop=a.find(WP+"docPr")
            assert prop.get("descr")==SHAPES[i]
            ids.add(prop.get("id"))
            assert a.get("relativeHeight")==("88" if i==7 else "12")
            assert a.get("behindDoc")==str(int(i==8))
            assert [a.get("dist"+k) for k in "LTRB"]==["0","0","76200","76200"]
            assert a.get("simplePos")==str(int(i==2))
            if i==2:
                assert a.find(WP+"simplePos").attrib=={"x":"1219200","y":"1143000"}
            if i >= 13:
                expect = [("insideMargin" if i < 15 else "outsideMargin", "center")] * 2
            elif i >= 9:
                expect = [("margin", "inside" if i < 11 else "outside")] * 2
            elif i == 0:
                expect = [("page", "center")] * 2
            elif i == 1:
                expect = [("margin", "right"), ("margin", "bottom")]
            elif i in (2, 7, 8):
                expect = [("page", 1524000)] * 2
            else:
                expect = [("column", "left"), ("paragraph", 0)]
            extent = a.find(WP+"extent")
            assert (int(extent.get("cx")), int(extent.get("cy"))) == (
                (228600,304800) if i >= 13 else (952500,1066800))
            for axis,(origin,value) in zip("HV",expect):
                pos = a.find(WP+"position"+axis)
                assert pos.get("relativeFrom")==origin
                child,=pos
                assert child.tag==WP+("align" if isinstance(value,str) else "posOffset") and child.text==str(value)
            mode = {3:"Square",4:"Tight",5:"Through",6:"TopAndBottom"}.get(i,"None")
            wrap = a.find(WP+"wrap"+mode)
            assert wrap is not None
            if i in (3,4,5):
                assert wrap.get("wrapText")=="right"
            if i in (4,5):
                path = wrap.find(WP+"wrapPolygon")
                assert path.get("edited")=="1"
                assert [v.tag for v in path]==[WP+"start"]+[WP+"lineTo"]*4
                assert [(int(v.get("x")),int(v.get("y"))) for v in path]==[
                    (0,0),(21600,0),(10800,21600),(0,21600),(0,0)]
            rel = rels[prop.find(A+"hlinkClick").get(R+"id")]
            assert rel.get("TargetMode")=="External" and rel.get("Target")==LINKS[int(i!=8)]
            picture = rels[next(a.iter(A+"blip")).get(R+"embed")].get("Target")
            source = "Inline" if i==8 else "Floating"
            assert doc.read("word/"+picture)==original.read("word/media/"+source+".png")
        assert len(ids)==len(SHAPES)


def check_pdf(data,edited=True, *, libreoffice=False, blank=False):
    rows,boxes,differences={},{},[]
    parity = {}
    with pymupdf.open(stream=data,filetype="pdf") as pdf:
        assert len(pdf)==len(PAGES)+int(blank), len(pdf)
        if blank:
            assert not pdf[8].get_text().strip() and not pdf[8].get_links() and not pdf[8].get_image_info()
        for i,label in enumerate(PAGES):
            page = pdf[i + int(blank and i>=8)]
            title=label+"Title"+("!" if edited and i==0 else "")
            words=page.get_text("words")
            loc={w[4]:w[:4] for w in words}
            assert len(words)==10 and loc.keys()=={title,*("Row"+str(j) for j in range(9))},(label,loc)
            lines=[loc["Row"+str(j)] for j in range(9)]
            assert all(14<below[1]-above[1]<18 for above,below in zip(lines,lines[1:])),lines
            links=page.get_links()
            assert sorted(l["uri"] for l in links)==sorted(LINKS if i==7 else LINKS[1:])
            x,y=POSITIONS[i ^ 1 if blank and i>=8 else i]
            w,h = (18,24) if i>=12 else (75,84)
            for link in links:
                box=link["from"]
                assert abs(box.width-w)<1.1 and abs(box.height-h)<1.1,(label,box)
                if libreoffice and i>=8 and (abs(box.x0-x)>=1.1 or abs(box.y0-y)>=1.1):
                    # Writer 26.8 treats both vertical alignments as top and
                    # centers margin-band objects on a different reference.
                    observed = {9:(327,36),10:(327,36),12:(207,109.4),13:(207,109.4),
                                14:(219,109.4),15:(219,109.4)}
                    assert i in observed, (label,box)
                    parity[label] = dict(expected=[x,y], actual=[round(box.x0,2),round(box.y0,2)])
                    x,y = observed[i]
                assert abs(box.x0-x)<1.1,(label,box)
                if y is not None:
                    assert abs(box.y0-y)<1.1,(label,box)
                else:
                    assert 43<box.y0<60,(label,box)
            boxes[label]=[round(v,2) for v in box]
            # All pages have the green upper-left quadrant. The rear layer is red.
            pixel=page.get_pixmap().pixel(round(box.x0+w*.2),round(box.y0+h*.21))
            assert pixel[1]>145 and pixel[0]<50 and pixel[2]<100,(label,pixel)
            if i>=12:
                # A full-page opaque layer can hide text that still extracts.
                row=page.get_pixmap(clip=pymupdf.Rect(loc["Row3"]), colorspace=pymupdf.csGRAY)
                assert sum(v<150 for v in row.samples)>12, (label,"hidden row")
            xs=rows[label]=[round(w[0],2) for w in lines]
            assert all(abs(v-54)<1.5 for v in xs[6:])
            if i in (3,4,5):
                assert abs(xs[0]-135)<1.5
                rectangle=all(abs(v-135)<1.5 for v in xs[:6])
                if i==3:
                    assert rectangle
                elif rectangle and libreoffice:
                    differences.append(label)
                else:
                    assert all(4<xs[j]-xs[j+1]<10 for j in range(5)),(label,xs)
            else:
                assert all(abs(v-54)<1.5 for v in xs)
                if i==6:
                    assert 4<lines[0][1]-box.y1<16
    return dict(pages=len(PAGES)+int(blank),link_rects=boxes,line_starts=rows,rectangular_contours=differences,parity_differences=parity)


def verify(files):
    assert files[SOURCE.name]==SOURCE.read_bytes()
    check_docx(files["anchors-edited.docx"],True)
    result = check_pdf(files["anchors-reopened.pdf"])
    result["even_section"] = check_pdf(files["anchors-parity.pdf"], blank=True)
    return result
