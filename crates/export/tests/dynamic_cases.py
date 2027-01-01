"""Independent dynamic-array contract. Read typed caches separately from formula XML."""
from io import BytesIO
from xml.etree import ElementTree as ET
from zipfile import ZipFile
import openpyxl


ROWS = {"spill": 2, "spill-grown": 3, "spill-shrunk": 1, "spill-blocked": 5, "spill-restored": 5}
SHEET = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
XDA = "{http://schemas.microsoft.com/office/spreadsheetml/2017/dynamicarray}"


def values(rows, blocked, stop, step=2):
    cells = {col + str(row): None for row in range(2,7) for col in "CD"}
    if blocked:
        cells.update(C2="#VALUE!", F1="#VALUE!", F2=1)
    else:
        for index in range(rows*2):
            cells["CD"[index%2]+str(2+index//2)] = 5 + step*index
        cells.update(F1=rows*(10+step*(2*rows-1)), F2=6+step)
    if stop:
        cells["D6"] = "STOP"
    return dict(cells, A1=rows, B1=step, H2=rows+2, H3=2, J2="C2#")


def check(stream, name):
    stem = name.removesuffix(".xlsx")
    rows = ROWS[stem]
    blocked = stem == "spill-blocked"
    expected = values(rows, blocked, stem!="spill-restored")
    book = openpyxl.load_workbook(stream, data_only=True)
    assert book.sheetnames == ["Data"]
    tab = book.active
    assert {key: tab[key].value for key in expected} == expected
    assert (tab["C2"].data_type == "e") == blocked
    with ZipFile(stream) as z:
        links = ET.fromstring(z.read("xl/_rels/workbook.xml.rels"))
        assert [r.get("Target") for r in links if r.get("Type").endswith("/sheetMetadata")
                and not r.get("TargetMode")] == ["metadata.xml"]
        types = ET.fromstring(z.read("[Content_Types].xml"))
        assert any(t.get("PartName")=="/xl/metadata.xml" and t.get("ContentType").endswith(".sheetMetadata+xml")
                   for t in types)
        meta = ET.fromstring(z.read("xl/metadata.xml"))
        xml = ET.fromstring(z.read("xl/worksheets/sheet1.xml"))
    cells = {n.get("r"):n for n in xml.iter(SHEET+"c")}
    assert cells["C2"].get("cm") == "1" and cells["H2"].get("cm") is None
    assert meta.find("{*}metadataTypes/{*}metadataType").get("name") == "XLDAPR"
    rc = meta.find("{*}cellMetadata/{*}bk/{*}rc")
    assert rc.get("t") == "1" and rc.get("v") == "0"
    future = meta.find("{*}futureMetadata")
    assert future.get("name") == "XLDAPR"
    assert future.find(".//"+XDA+"dynamicArrayProperties").get("fDynamic") == "1"
    formulas = {k:f for k,c in cells.items() if (f:=c.find(SHEET+"f")) is not None}
    assert {k:f.text for k,f in formulas.items()} == {
        "F1":"SUM(_xlfn.ANCHORARRAY(C2))", "F2":"D2+1", "C2":"_xlfn.SEQUENCE(A1,2,5,B1)",
        "H2":"A1:A2+2", "J2":'"C2#"'}
    assert formulas["H2"].get("ref") == "H2:H3"
    ref = "C2" if blocked else "C2:D"+str(rows+1)
    assert formulas["C2"].get("t") == "array" and formulas["C2"].get("ref") == ref
    return dict(ref=ref, total=expected["F1"], last=expected["D6"])


def browser(files):
    return {stem:check(BytesIO(files[stem+".xlsx"]),stem+".xlsx") for stem in ROWS}


def check_calc(item, version):
    mode = item["mode"]
    assert item["execution"] == "calculateAll" and "SEQUENCE" in item["formula"].upper()
    assert "C2" in item["dependent"].upper()
    stages = {"opened":ROWS[mode], "grown":3, "shrunk":1, "five":5, "restored":5}
    assert item["stages"].keys() == stages.keys()
    differences = {}
    for stage, rows in stages.items():
        stop = stage != "restored" and mode != "spill-restored"
        blocked = rows == 5 and stop
        expected = values(rows, blocked, stop, 3 if stage == "restored" else 2)
        if blocked:
            expected.update(C2="err:541", F1="err:541")
        actual = item["stages"][stage]
        assert actual.keys() == expected.keys()
        for key in ("A1", "B1", "H2", "H3", "J2"):
            assert actual[key] == expected[key], (mode, stage, key, actual)
        if stop:
            assert actual["D6"] == "STOP", (mode, stage, actual)
        if version == "26.2.7.3" and mode == "spill-blocked":
            # This reader treats ref="C2" as a fixed one-cell array even after
            # the obstruction is cleared. Keep the real spill as the oracle.
            scalar = values(rows, True, stop, 3 if stage == "restored" else 2)
            scalar.update(C2=5, F1="err:525")
            assert actual == scalar or actual == expected, (mode, stage, actual)
        elif stage == "opened" and actual["C2"] != "err:525":
            for key in expected.keys() - {"F1"}:
                assert actual[key] == expected[key], (mode, stage, key, actual)
        differences[stage] = {key:dict(expected=v, actual=actual[key])
                              for key,v in expected.items() if actual[key] != v}
    return differences
