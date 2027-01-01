"""Independent checks for reversed numeric scatter axes and unequal series."""
from io import BytesIO
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import openpyxl
from pptx import Presentation


def pairs(x):
    return [{"values-x": [-2, 2, 6], "values-y": [2, 5, 8]},
            {"values-x": [x, 0], "values-y": [4, 6]}]


def check(stream, name):
    slides = name.endswith(".pptx")
    prefix = "ppt" if slides else "xl"
    with ZipFile(stream) as archive:
        root = ET.fromstring(archive.read(prefix + "/charts/chart1.xml"))
        if slides:
            data = BytesIO(archive.read("ppt/embeddings/chart1.xlsx"))
    assert root.find(".//{*}dispBlanksAs").get("val") == "gap"
    plot = root.find(".//{*}plotArea")
    scatter = plot.find("{*}scatterChart")
    assert scatter.find("{*}scatterStyle").get("val") == "marker"
    ids = [node.get("val") for node in scatter.findall("{*}axId")]
    axes = {a.find("{*}axId").get("val"): a for a in plot.findall("{*}valAx")}
    assert len(axes) == 2 and set(ids) == set(axes)
    for i, key in enumerate(ids):
        axis = axes[key]
        assert axis.find("{*}crossAx").get("val") == ids[1-i]
        assert axis.find("{*}axPos").get("val") == ("b", "l")[i]
        scale = axis.find("{*}scaling")
        assert scale.find("{*}orientation").get("val") == ("maxMin", "minMax")[i]
        assert float(scale.find("{*}min").get("val")) == (-2, 0)[i]
        assert float(scale.find("{*}max").get("val")) == 10
        assert float(axis.find("{*}majorUnit").get("val")) == 2
    book = openpyxl.load_workbook(data if slides else stream, data_only=True)
    sheet = book["Data" if slides else "Q1's Data"]
    if slides:
        chart = Presentation(stream).slides[0].shapes[0].chart
        assert [(s.name, s.values) for s in chart.series] == [("West", (2,5,8)), ("East", (4,6))]
        assert list(sheet.values)[0] == (None,"West",None,"East")
    else:
        chart, = book["Report"]._charts
        assert chart.scatterStyle == "marker"
        assert [s.tx.v for s in chart.series] == ["West","East"]
    series = scatter.findall("{*}ser")
    assert len(series) == 2
    for i, expected in enumerate(pairs(4)):
        marker = series[i].find("{*}marker")
        assert marker.find("{*}symbol").get("val") == "circle"
        assert marker.find(".//{*}srgbClr").get("val") == ("336699","D97706")[i]
        assert series[i].find("{*}spPr/{*}ln/{*}noFill") is not None
        for j, (role, values) in enumerate(expected.items()):
            col = "ABCD"[2*i+j]
            tag = ("xVal","yVal")[j]
            ref = series[i].find(f"{{*}}{tag}/{{*}}numRef")
            address = f"{col}2:{col}{len(values)+1}"
            source = "Data!" if slides else "'Q1''s Data'!"
            assert ref.findtext("{*}f").replace("$","") == source + address
            if not slides:
                assert getattr(chart.series[i],tag).numRef.f.replace("$","") == source + address
            assert [cell.value for (cell,) in sheet[address]] == values, role
            cache = ref.find("{*}numCache")
            assert int(cache.find("{*}ptCount").get("val")) == len(values)
            assert [(int(pt.get("idx")),float(pt.findtext("{*}v"))) for pt in cache.findall("{*}pt")] == list(enumerate(values))


def verify_observations(folder, observed, digest):
    assert len(observed) == 4
    for ext in ("xlsx", "pptx"):
        for suffix, x in [("",10), ("-edited",4)]:
            name = "scatter-axes" + suffix + "." + ext
            record = observed[name]
            assert record["sha256"] == digest(folder / name)
            assert record["orientation"] == "REVERSE"
            assert record["series"] == pairs(x)
            if ext == "xlsx":
                assert record["changed"] == pairs(-1.5)
    return observed
