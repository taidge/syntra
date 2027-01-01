"""Independent oracles for shared PNG alpha and text clipping in paint-limits.pptx."""
import hashlib
import json
from pathlib import Path
import sys
from zipfile import ZipFile

from pptx import Presentation

PREFIX = "paint-limits"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_package(package, edited):
    original = Path(__file__).parent/"fixtures"/(PREFIX+".pptx")
    with ZipFile(original) as source:
        png = source.read("ppt/media/image1.png")
    with ZipFile(package) as archive:
        media = [n for n in archive.namelist() if n.startswith("ppt/media/") and not n.endswith("/")]
        assert len(media) == 1 and archive.read(media[0]) == png
    deck = Presentation(package)
    assert len(deck.slides) == 1 and (deck.slide_width, deck.slide_height) == (9144000,6858000)
    shapes = list(deck.slides[0].shapes)
    assert len(shapes) == 12
    for i, amounts in enumerate([[],[25000 if edited else 50000],[0],[200000,50000]]):
        picture = shapes[i]
        assert picture.image.blob == png
        assert [n/9525 for n in (picture.left,picture.top,picture.width,picture.height)] == [56+i*216,48,180,120]
        blip = picture._element.find("{*}blipFill/{*}blip")
        assert [child.tag.split("}")[-1] for child in blip] == ["alphaModFix"]*len(amounts)
        assert [int(child.get("amt")) for child in blip] == amounts
    for i, shape in enumerate(shapes[4:8]):
        expected = "FIRST\nLOWER" if i >= 2 else "M"*10
        assert shape.text == expected
        body = shape._element.find("{*}txBody/{*}bodyPr")
        assert body.get("wrap") == "none"
        assert body.get("horzOverflow") == ("clip" if i==0 and not edited else "overflow")
        assert body.get("vertOverflow") == ("clip" if i==2 or (i==3 and edited) else "overflow")


    for i, shape in enumerate(shapes[8:]):
        body = shape._element.find("{*}txBody/{*}bodyPr")
        assert body.get("vertOverflow") == "ellipsis"
        assert body.get("wrap") == ("square" if i == 2 else "none")
        assert shape.text == ["FIRST\nLOWER","FIRST\nLOWER","FIRST LOWER","FIRST"][i]
        height = 136 if edited and i < 3 else [50,80,50,48][i]
        assert [n/9525 for n in (shape.left,shape.top,shape.width,shape.height)] == [36+232*i,556,176,height]
        paragraphs = shape._element.findall("{*}txBody/{*}p")
        assert [p.find("{*}pPr/{*}lnSpc/{*}spcPts").get("val") for p in paragraphs] == [
            ["3600","3600"], ["3600","3000"], ["3600"], ["3600"]][i]
        if i == 1:
            assert paragraphs[1].find("{*}pPr/{*}spcBef/{*}spcPts").get("val") == "600"


def raster(pm, edited, impress=False):
    assert abs(pm.width/pm.height-4/3)<.01 and pm.width >= 320
    def pixel(x,y):
        return pm.pixel(int(x*pm.width/960), int(y*pm.height/720))[:3]
    # Independent source-over arithmetic. Alpha is clamped after each step.
    def expected(factors):
        result = []
        for rgb, byte in [("ff0000",255),("00ff00",128),("0000ff",64),("ffff00",0)]:
            a = byte/255
            for f in factors:
                a = min(1,a*f)
            result.append([round(n*a+255*(1-a)) for n in bytes.fromhex(rgb)])
        return result
    def close(actual, wanted):
        return all(abs(a-b)<=4 for p,q in zip(actual,wanted,strict=True) for a,b in zip(p,q,strict=True))
    issues = []
    ramps = []
    for i,factors in enumerate([[],[.25 if edited else .5],[0],[2,.5]]):
        actual = [pixel(78+216*i+45*j,90) for j in range(4)]
        ramps.append(actual)
        if not close(actual,expected(factors)):
            assert impress and i==3 and close(actual,expected([.5])), (i,actual,expected(factors))
            issues.append("alpha-chain")
    # Test ink, not text extraction. Clipped strings can remain searchable.
    def ink(x,y,w,h):
        return sum(min(pixel(a,b))<140 for a in range(x,x+w,2) for b in range(y,y+h,2))
    counts = []
    for offset in (0,460):
        inside = ink(60+offset,222,90,102)
        outside = ink(167+offset,222,253,102)
        first = ink(60+offset,410,260,58)
        lower = ink(60+offset,478,260,75)
        counts.append([inside,outside,first,lower])
        assert min(inside,first)>35, counts
        if offset or edited:
            assert outside>60, counts
        elif outside:
            assert impress and outside>60, counts
            issues.append("horizontal-clip")
        if offset and not edited:
            assert lower>35, counts
        else:
            assert lower==0, counts
    # The last FIRST fits exactly and supplies a same-renderer reference.
    # Sample three separate groups of ink immediately following the word,
    # without counting the characters of the hidden second line.
    frames = []
    for i in range(4):
        x = 36 + i*232
        first = ink(x,556,92,48)
        lower = ink(x,606,175,74)
        assert first > 35, (i,first)
        assert (lower > 35 if edited and i < 3 else lower == 0), (i,lower)
        dots = []
        for dx in range(94,169):
            ys = [y for y in range(556,605) if min(pixel(x+dx,y)) < 140]
            if not ys:
                continue
            if not dots or dx > dots[-1][1]+1:
                dots.append([dx,dx,min(ys),max(ys)])
            else:
                dots[-1][1] = dx
                dots[-1][2] = min(dots[-1][2],min(ys))
                dots[-1][3] = max(dots[-1][3],max(ys))
        if not edited and i < 3:
            if not dots and impress:
                issues.append("missing-ellipsis-"+str(i+1))
            else:
                assert len(dots) == 3 and all(1 <= b-a <= 9 and 1 <= d-c <= 9 and c >= 577
                                              for a,b,c,d in dots), (i,dots)
                assert max(d[3] for d in dots)-min(d[3] for d in dots) <= 2
        else:
            assert not dots, (i,dots)
        frames.append(dict(first=first, lower=lower, dots=dots))
    return dict(result="diverged" if issues else "matched", differences=issues,
                pixels=ramps, ink=counts, frames=frames, samples=36)


def inspect_pdf(path, edited, impress, raster):
    import pymupdf as pdf
    with pdf.open(path) as doc:
        assert len(doc)==1
        page=doc[0]
        assert abs(page.rect.width-720)<.2 and abs(page.rect.height-540)<.2
        return raster(page.get_pixmap(matrix=pdf.Matrix(4/3,4/3)),edited,impress)


def verify_folder(folder, browser):
    return verify_visual(folder,browser,PREFIX,check_package,raster)


def verify_visual(folder, browser, prefix, check_package, raster):
    import pymupdf as pdf
    result={}
    for suffix in ("","-saved","-edited"):
        stem=prefix+suffix
        source=folder/(stem+".pptx")
        edited=suffix=="-edited"
        check_package(source,edited)
        item=result[stem]=dict(sha256=sha(source))
        if browser and suffix=="-saved":
            continue
        if browser:
            for kind in ("canvas","thumbnail"):
                png=folder/(stem+"-"+kind+".png")
                item[kind]=dict(sha256=sha(png),**raster(pdf.Pixmap(str(png)),edited))
        path=folder/(stem+".pdf")
        item["pdf"]=dict(sha256=sha(path),**inspect_pdf(path,edited,not browser,raster))
    if not browser:
        before=result[prefix]["pdf"]
        saved=result[prefix+"-saved"]["pdf"]
        assert before["differences"]==saved["differences"]
        assert before["pixels"]==saved["pixels"]
    return result


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Paint validation requires assertions")
    folder=Path(sys.argv[1])
    assert sha(folder/(PREFIX+".pptx"))==sha(Path(__file__).parent/"fixtures"/(PREFIX+".pptx"))
    assert sys.argv[2] in ("browser","impress")
    print(json.dumps(dict(checks=verify_folder(folder,sys.argv[2]=="browser"),
                          script_sha256=sha(Path(__file__)), result="passed")))
