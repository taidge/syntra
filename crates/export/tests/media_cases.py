"""Read native movie, poster, groups and editable charts independently of Syntra."""
import hashlib
from io import BytesIO
import openpyxl
import json
from pathlib import Path
import sys
from zipfile import ZipFile

from pptx import Presentation

PREFIX = "media-turns"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_package(package, edited, refreshed=False):
    literal=isinstance(package,Path) and package.name==PREFIX+".pptx"
    fixtures = Path(__file__).parent/"fixtures"
    with ZipFile(fixtures/(PREFIX+".pptx")) as original:
        png = original.read("ppt/media/image1.png")
    movie = (fixtures/"motion.mp4").read_bytes()
    with ZipFile(package) as archive:
        streams = [archive.read(n) for n in archive.namelist() if n.startswith("ppt/media/") and not n.endswith("/")]
        assert sorted(streams) == sorted([png,movie])
    deck = Presentation(package)
    assert len(deck.slides)==1 and (deck.slide_width,deck.slide_height)==(9144000,6858000)
    slide = deck.slides[0]
    video,group,plot,reference = slide.shapes
    def transform(node, h=False, v=False, rotation=0):
        assert int(node.get("rot",0)) == rotation*60000
        assert (node.get("flipH","0")=="1",node.get("flipV","0")=="1")== (h,v)
    def bounds(shape):
        return tuple(n/9525 for n in (shape.left,shape.top,shape.width,shape.height))
    assert bounds(video)==(100,110,240,144)
    pic = video._element
    transform(pic.find("{*}spPr/{*}xfrm"),not edited,edited,90)
    assert pic.find(".//{*}hlinkClick").get("action")=="ppaction://media"
    def media(node,key,kind):
        rid = node.get(R+key)
        rel = slide.part.rels[rid]
        assert not rel.is_external and rel.reltype.endswith("/"+kind)
        return rel.target_part
    legacy = media(pic.find(".//{*}videoFile"),"link","video")
    stream = media(pic.find(".//{http://schemas.microsoft.com/office/powerpoint/2010/main}media"),"embed","media")
    assert legacy is stream and stream.content_type=="video/mp4" and stream.blob==movie
    blip = pic.find("{*}blipFill/{*}blip")
    assert media(blip,"embed","image").blob==png
    assert blip.find("{*}alphaModFix").get("amt")=="75000"
    assert int(pic.find("{*}blipFill/{*}srcRect").get("l"))==25000
    transform(group._element.xfrm,not edited,edited)
    assert bounds(group)==(40,430,360,120)
    letter,nested = group.shapes
    transform(nested._element.xfrm,v=True)
    assert letter.text=="F" and nested.shapes[0].text=="L"
    assert bounds(letter)==(0,0,120,120) and bounds(nested)==(240,0,120,120)
    transform(plot._element.find("{*}xfrm"),not edited,edited)
    transform(reference._element.find("{*}xfrm"))
    for frame,y,title in [(plot,25,"F"),(reference,385,"Updated" if edited else "F")]:
        assert bounds(frame)==(450,y,480,300)
        chart = frame.chart
        assert chart.chart_title.text_frame.text == title
        series, = chart.series
        changed = refreshed and y==25
        name, labels, values = (("Net & tax", ["East", "West"], [3.5,-18]) if changed
                                else ("Sales", ["A","B"], [1,6]))
        assert list(series.values)==values
        assert [c.label for c in chart.plots[0].categories]==labels
        if literal:
            assert series._ser.find("{*}tx/{*}v").text==name
            continue
        assert series.name==name
        external = chart._chartSpace.find("{*}externalData")
        assert external is not None and external.find("{*}autoUpdate").get("val")=="0"
        rid = external.get(R+"id")
        assert rid in chart.part.rels
        relation = chart.part.rels[rid]
        assert not relation.is_external and relation.reltype == R[1:-1]+"/package"
        book = relation.target_part
        assert book.content_type=="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        assert book.partname == f"/ppt/embeddings/chart{1 if y==25 else 2}.xlsx"
        sheet = openpyxl.load_workbook(BytesIO(book.blob), data_only=False)["Data"]
        assert list(sheet.values)==[(None,name), *zip(labels,values,strict=True)]
        for group,kind,formula in [("tx","str","Data!$B$1"),("cat","str","Data!$A$2:$A$3"),("val","num","Data!$B$2:$B$3")]:
            ref = series._ser.find("{*}"+group+"/{*}"+kind+"Ref")
            assert ref is not None and ref.find("{*}f").text==formula
            cache = ref.find("{*}"+kind+"Cache")
            count = 1 if group=="tx" else 2
            assert int(cache.find("{*}ptCount").get("val"))==count
            assert [int(pt.get("idx")) for pt in cache.findall("{*}pt")]==list(range(count))


def change_source(payload):
    """Simulate a worksheet edit made before a consumer refreshes the chart."""
    book=openpyxl.load_workbook(BytesIO(payload))
    sheet=book["Data"]
    sheet["B1"]="Net & tax"
    sheet["A2"],sheet["A3"]="East","West"
    sheet["B2"],sheet["B3"]=3.5,-18
    result=BytesIO()
    book.save(result)
    return result.getvalue()


def edit_workbook(folder):
    saved=folder/"media-turns-edited.pptx"
    check_package(saved,True)
    with ZipFile(saved) as src, ZipFile(folder/"worksheet-edited.pptx","w") as dest:
        for item in src.infolist():
            data=src.read(item)
            if item.filename=="ppt/embeddings/chart1.xlsx":
                data=change_source(data)
            dest.writestr(item,data)


def raster(pm, edited, impress=False):
    assert abs(pm.width/pm.height-4/3)<.01 and pm.width>=320
    def pixel(x,y):
        return pm.pixel(int(x*pm.width/960),int(y*pm.height/720))[:3]
    problems=[]
    def compare(test,label,details):
        if not test:
            assert impress, (label,details)
            problems.append(label)

    # Cropping leaves green, blue and yellow, then reflection precedes rotation.
    colors=[(64,255,64),(64,64,255),(255,255,64)]
    if not edited:
        colors.reverse()
    pixels=[pixel(x,y) for y in (102,182,262) for x in (176,264)]
    compare(all(abs(u-v)<=5 for actual,expected in zip(pixels,[c for c in colors for _ in range(2)],strict=True)
                for u,v in zip(actual,expected,strict=True)), "poster",pixels)

    def glyph(x,y,w,h):
        # Pairs of opposite ink projections distinguish F, L and mirrored glyphs.
        dots=[(a,b) for a in range(x,x+w) for b in range(y,y+h) if max(pixel(a,b))<140]
        if not dots:
            return None
        xs,ys=zip(*dots)
        def weights(axis):
            low,high=min(axis),max(axis)
            return sum(2*v<low+high for v in axis)/len(axis)
        return [len(xs),round(weights(xs),3),round(weights(ys),3)]
    letters=[glyph(x,420,120,140) for x in (40,280)]
    for name,ink in zip(("FL" if edited else "LF"),letters):
        compare(ink and ink[0]>250 and ink[1]>.57 and (ink[2]>.54 if name=="F" else ink[2]<.45),name,ink)

    def bars(y):
        bins=[0,0,0,0]
        for a in range(450,930,2):
            for b in range(y,y+300,2):
                r,g,blue=pixel(a,b)
                if blue>140 and r<60 and blue-g>35:
                    bins[(a>=690)+2*(b>=y+150)]+=1
        return bins
    upper,lower=bars(25),bars(385)
    assert sum(lower)>600 and lower[1]+lower[3]>2*(lower[0]+lower[2]), lower
    order=(2,3,0,1) if edited else (1,0,3,2)
    compare(all(abs(upper[i]-lower[j])<=max(70,.12*lower[j]) for i,j in enumerate(order)),"chart",[upper,lower])
    title=glyph(640,265 if edited else 25,100,60)
    compare(title and title[0]>60 and title[1]>.54 and title[2]>.53,"chart-title",title)
    return dict(result="diverged" if problems else "matched",differences=problems,
                pixels=pixels, letters=letters,bars=[upper,lower],title=title,samples=11)


def verify_folder(folder, browser):
    from paint_cases import verify_visual
    return verify_visual(folder,browser,PREFIX,check_package,raster)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Media validation requires assertions")
    folder=Path(sys.argv[1])
    assert sha(folder/(PREFIX+".pptx"))==sha(Path(__file__).parent/"fixtures"/(PREFIX+".pptx"))
    if sys.argv[2]=="edit-workbook":
        edit_workbook(folder)
        sys.exit(0)
    assert sys.argv[2] in ("browser","impress")
    browser=sys.argv[2]=="browser"
    sources={}
    if browser:
        stale=folder/"worksheet-edited.pptx"
        refreshed=folder/"chart-refreshed.pptx"
        with ZipFile(stale) as changed, ZipFile(folder/"media-turns-edited.pptx") as initial:
            assert set(changed.namelist())==set(initial.namelist())
            assert [p for p in changed.namelist() if changed.read(p)!=initial.read(p)]==["ppt/embeddings/chart1.xlsx"]
            sheet=openpyxl.load_workbook(BytesIO(changed.read("ppt/embeddings/chart1.xlsx")))["Data"]
            assert list(sheet.values)==[(None,"Net & tax"),("East",3.5),("West",-18)]
        check_package(refreshed,True,True)
        sources={p.name:sha(p) for p in (stale,refreshed)}
    print(json.dumps(dict(checks=verify_folder(folder,browser), workbook=sources,
                          script_sha256=sha(Path(__file__)), result="passed")))
