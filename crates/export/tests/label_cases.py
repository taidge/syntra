"""Check label properties at their owning level and placement on the rendered bars."""
from io import BytesIO
from pathlib import Path
from xml.etree import ElementTree as ET
import sys

import fitz
import openpyxl
from pptx import Presentation

SOURCE = "label-positions.pptx"
COLORS = ("#336699", "#d97706")
TEXT = ("25.0%", "(50.0%)", "75.0%", "(62.5%)", "45.00%", "(0.800)", "C / 60.00%")


def check(stream, edited):
    chart = Presentation(stream).slides[0].shapes[0].chart
    assert [s.values for s in chart.series] == [(.25,-.5,.75,-.625), (.45,-.8,.6,-.35)]
    root = ET.fromstring(chart.part.blob)
    plot = root.find(".//{*}barChart")
    assert plot.find("{*}barDir").get("val") == ("bar" if edited else "col")
    direction = root.find(".//{*}valAx/{*}scaling/{*}orientation")
    assert direction.get("val") == ("maxMin" if edited else "minMax")
    a,b = plot.findall("{*}ser")
    assert [series.findtext("{*}tx/{*}v") for series in (a,b)] == ["Forecast","Result"]

    def prop(group, position, code=None, linked=False, category=False):
        assert group is not None
        assert group.find("{*}dLblPos").get("val") == position
        fmt = group.find("{*}numFmt")
        if code is None:
            assert fmt is None
        else:
            assert fmt.get("formatCode") == code and fmt.get("sourceLinked") == str(int(linked))
        for key in ("showVal","showCatName","showSerName","showPercent"):
            visible = key == "showVal" or (category and key=="showCatName")
            assert group.find("{*}"+key).get("val") == str(int(visible))

    prop(plot.find("{*}dLbls"), "inEnd" if edited else "outEnd", "0.0%;[Red](0.0%)")
    signed = a.find("{*}dLbls")
    prop(signed,"inEnd" if edited else "outEnd","0.0%;[Red](0.0%)")
    assert [point.find("{*}idx").get("val") for point in signed.findall("{*}dLbl")] == ["1","3"]
    for point in signed.findall("{*}dLbl"):
        assert point.find("{*}showVal").get("val") == "1"
        assert point.find("{*}showCatName").get("val") == "0"
        assert point.find("{*}numFmt") is None and point.find("{*}dLblPos") is None
    local = b.find("{*}dLbls")
    prop(local,"ctr","0.00%", linked=True)
    points = local.findall("{*}dLbl")
    assert [p.find("{*}idx").get("val") for p in points] == ["1","2","3"]
    prop(points[0],"inEnd","0.000;[Red](0.000)")
    prop(points[1],"inBase",category=True)
    assert points[1].findtext("{*}separator") == " / "
    assert points[2].find("{*}delete").get("val") == "1"
    assert b.findtext("{*}val/{*}numRef/{*}numCache/{*}formatCode") == "0.00%"
    raw = chart.part.chart_workbook.xlsx_part.blob
    sheet = openpyxl.load_workbook(BytesIO(raw))["Data"]
    assert all(sheet["C"+str(row)].number_format == "0.00%" for row in range(2,6))


def inspect_svg(blob, edited):
    svg = ET.fromstring(blob)
    labels = [t for t in svg.findall(".//{*}text") if t.get("fill","").lower() in ("#ff0000","#111111")]
    assert [t.text for t in labels] == list(TEXT)
    baseline = 0.35 * float(svg.find(".//{*}g[@font-size]").get("font-size"))
    bars = [r for r in svg.findall(".//{*}rect") if r.get("fill","").lower() in COLORS]
    assert len(bars)==8
    for index,(bar,label) in enumerate(zip(bars,labels)):
        assert label.get("fill").lower() == ("#ff0000" if index in (1,3,5) else "#111111")
        x,y,w,h = [float(bar.get(k)) for k in ("x","y","width","height")]
        tx,ty = float(label.get("x")),float(label.get("y"))-baseline
        assert bar.get("fill").lower() == COLORS[index//4]
        if edited:
            assert abs(ty-y-h/2)<0.2
            length, offset = w, tx-x if index%2 else x+w-tx
            anchor = ("middle" if index==4 else "end" if index%2 or index==6 else "start")
            assert label.get("text-anchor") == anchor
        else:
            assert abs(tx-x-w/2)<0.2
            length, offset = h, ty-y if index%2 else y+h-ty
            assert label.get("text-anchor") == "middle"
        if index==4:
            assert abs(offset-length/2)<0.2
        elif index==6:
            assert 0 < offset < 0.3*length
        elif index<4 and not edited:
            assert offset>length
        else:
            assert length*0.65 < offset < length


def inspect_pdf(blob,edited):
    with fitz.open(stream=blob,filetype="pdf") as doc:
        page, = doc
        assert not page.search_for("35.00%")
        bars = [item["rect"] for item in page.get_drawings() if item["fill"]
                and "#"+"".join(f"{round(n*255):02x}" for n in item["fill"]) in COLORS]
        assert len(bars)==8, bars
        for index,(rect,text) in enumerate(zip(bars,TEXT)):
            matches = page.search_for(text)
            assert len(matches)==1,(text,page.get_text())
            box, = matches
            cx,cy = (box.x0+box.x1)/2,(box.y0+box.y1)/2
            if edited:
                assert rect.y0 < cy < rect.y1 and rect.x0 < cx < rect.x1, (rect,box)
            else:
                assert rect.x0 < cx < rect.x1, (rect,box)
                if index<4:
                    assert (cy > rect.y1 if index%2 else cy < rect.y0), (rect,box)
                else:
                    assert rect.y0 < cy < rect.y1, (rect,box)


def verify_browser(files):
    for stage in ("saved","edited"):
        edited = stage=="edited"
        check(BytesIO(files[stage+".pptx"]),edited)
        inspect_svg(files[stage+".svg"],edited)
        inspect_pdf(files[stage+".pdf"],edited)


def verify_impress(folder, observed, readers, digest):
    assert readers["labels_validator_sha256"] == digest(Path(__file__))
    assert digest(folder / SOURCE) == digest(Path(__file__).with_name("fixtures") / SOURCE)
    cases = [c for c in readers["cases"] if c["check"]=="chart_labels"]
    assert len(cases)==12
    assert set(observed) == {SOURCE} | {c["fixture"] for c in cases}
    for c in cases:
        assert c["result"]=="passed" and c["expected_corruption_detected"]
        assert c["source_sha256"] == observed[SOURCE]["sha256"]
        assert c["sha256"] == observed[c["fixture"]]["sha256"]
    records = {}
    for name, record in observed.items():
        assert record["sha256"] == digest(folder / name)
        pdf = folder / (name+".pdf")
        assert record["pdf_sha256"] == digest(pdf)
        a,b = record["labels"]
        # UNO ChartDataLabelPlacement CENTER, INSIDE, OUTSIDE, NEAR_ORIGIN.
        assert [v["position"] for v in a] == [10 if "-edited" in name else 11]*4
        assert [v["position"] for v in b[:3]] == [1,10,12]
        assert [v["value"] for v in a+b] == [True]*7+[False]
        assert b[2]["category"] and not b[3]["category"]
        with fitz.open(pdf) as doc:
            page, = doc
            text = page.get_text().splitlines()
            assert not any("35.00%" in line for line in text)
        missing = [label for label in TEXT if label not in text]
        flags = [v["category"] for v in a+b]
        same = not missing and flags == [False]*6+[True,False]
        if name != SOURCE:
            assert same, (name, missing, flags, text)
        records[name] = dict(record,result="matched" if same else "diverged",missing=missing,text=text)
    return records


if __name__=="__main__":
    folder = Path(sys.argv[1])
    verify_browser({f.name:f.read_bytes() for f in folder.iterdir() if f.suffix in (".pptx",".svg",".pdf")})
