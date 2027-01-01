"""Independent checks of the OOXML experiment and the Calc divergence classifier."""
from copy import deepcopy
from io import BytesIO
from pathlib import Path
import sys
import unittest
from xml.etree import ElementTree as ET
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "e2e/tests"))
import series_scope

SOURCE = ROOT / "crates/export/tests/fixtures/named-series.xlsx"
DATA = "Q1's Data"
OWNER = "'Q1''s Data'"


class ScopeExperiment(unittest.TestCase):
    def test_only_order_names_and_probe_change(self):
        inputs = dict(series_scope.cases(SOURCE))
        self.assertEqual(len(inputs), 13)
        with ZipFile(SOURCE) as original:
            chart = ET.fromstring(original.read("xl/charts/chart1.xml"))
            series = chart.findall(".//{*}ser")
            for key, payload in inputs.items():
                with self.subTest(key=key), ZipFile(BytesIO(payload)) as package:
                    self.assertTrue(all(entry.create_system == 0 for entry in package.infolist()))
                    self.assertEqual(set(package.namelist()), set(original.namelist()))
                    for part in original.namelist():
                        if part not in ("xl/workbook.xml", "xl/charts/chart1.xml"):
                            self.assertEqual(package.read(part), original.read(part))
                    kind, order = key.split("/")
                    book = ET.fromstring(package.read("xl/workbook.xml"))
                    tabs = [tab.get("name") for tab in book.find("{*}sheets")]
                    self.assertEqual(tabs, {
                        "middle": ["Report", DATA, "Places"], "last": ["Report", "Places", DATA],
                        "chart-second": ["Places", "Report", DATA]}[order])
                    names = {(tabs[int(n.get("localSheetId"))] if "localSheetId" in n.attrib else None,
                              n.get("name")): n.text for n in book.find("{*}definedNames")}
                    local = "LocalAmounts" if kind in ("unshadowed","union_distinct") else "Amounts"
                    self.assertEqual(names[DATA, local],
                                     OWNER+"!$C$2:$C$3,"+OWNER+"!$C$4" if kind.startswith("union_")
                                     else OWNER+"!$C$2:$C$4")
                    self.assertEqual(names[None, "Amounts"].split("(")[0],
                                     {"index": OWNER+"!$B$2:INDEX", "offset": "OFFSET"}.get(
                                         kind, OWNER+"!$B$2:$B$4"))
                    for sheet in (None, "Places", DATA):
                        self.assertEqual(names[sheet, "ScopeProbe"], OWNER + "!$B$2:$B$4")
                    nodes = ET.fromstring(package.read("xl/charts/chart1.xml")).findall(".//{*}ser")
                    self.assertEqual([n.findtext("{*}val/{*}numRef/{*}f") for n in nodes],
                                     ["[0]!Amounts", OWNER + "!" + local, "[0]!ScopeProbe"])
                    for n, src in zip(nodes, [*series, series[0]], strict=True):
                        for tag in ("numCache", "strCache"):
                            self.assertEqual([ET.tostring(x) for x in n.findall(".//{*}"+tag)],
                                             [ET.tostring(x) for x in src.findall(".//{*}"+tag)])

    def test_probe_is_not_a_surviving_data_series(self):
        marker = OWNER + ".ScopeProbe"
        initial = dict(values=[[10],[20],[5]], labels=["East","West","South"],
                       internal=False, ranges=[[marker]])
        final = dict(initial, values=[[10],[37],[5]], labels=["East","Other","South"])
        record = dict(case="union_values/last", iteration=0, cells=[37,-4.5,"Other"],
                      opened=initial, before=deepcopy(initial), after=deepcopy(final))
        self.assertEqual(series_scope.classify(record, True), "data/missing_both")
        # The probe and the global series plot identical cells. Both ID and
        # cardinality must agree at every stage, including after recalculation.
        for stage in ("opened","before","after"):
            changed = deepcopy(record)
            changed[stage]["ranges"] = [["Amounts"]]
            with self.subTest(stage=stage), self.assertRaises(AssertionError):
                series_scope.classify(changed, True)
        record["case"] = "union_distinct/last"
        with self.assertRaises(AssertionError):
            series_scope.classify(record, True)
        for stage in ("opened","before","after"):
            record[stage]["ranges"] = [["Amounts"],[marker]]
            record[stage]["values"] = [row*2 for row in record[stage]["values"]]
        self.assertEqual(series_scope.classify(record, True), "data/missing_local")

    def test_unshadowed_refresh_changes_only_the_named_range(self):
        inputs = dict(series_scope.series_probe.variants(SOURCE))
        original = inputs["unshadowed"]
        for key in ("union_values","union_labels","index","offset"):
            changed = [name for name,part in inputs[key].items() if part != original[name]]
            self.assertEqual(changed, ["xl/workbook.xml"])
            self.assertIn(b'name="LocalAmounts" localSheetId="1"', inputs[key][changed[0]])
        self.assertEqual(inputs["baseline"]["xl/charts/chart1.xml"].count(b"!LocalAmounts"), 0)

    def test_correct_consumer_can_pass_every_variant(self):
        for case, _ in series_scope.cases(SOURCE):
            local = "LocalAmounts" if case.split("/")[0] in ("unshadowed", "union_distinct") else "Amounts"
            initial = dict(values=[[10,1,10], [20,2,20], [5,3,5]], labels=["East","West","South"],
                           ranges=[["Amounts"], [OWNER+"."+local], ["ScopeProbe"]], internal=False)
            final = dict(initial, values=[[10,1,10], [37,-4.5,37], [5,3,5]], labels=["East","Other","South"])
            record = dict(case=case, iteration=0, cells=[37,-4.5,"Other"],
                          opened=initial, before=initial, after=final)
            for single in (True, False):
                with self.subTest(case=case, single=single):
                    self.assertEqual(series_scope.classify(record, single), "global/matched")

    def test_strict_requires_global_probe_and_all_unmarked_controls(self):
        report = dict(version="26.2.7.3", differences=0, non_global=0, refresh={"index":"matched"})
        self.assertFalse(series_scope.check_runs([report], False))
        for change in (dict(differences=1), dict(non_global=1), dict(refresh={"index":"missing_first"}),
                       dict(refresh={"union_labels":"internal_cache"})):
            with self.subTest(change=change):
                self.assertTrue(series_scope.check_runs([{**report, **change}], False))

    def test_cross_version_matrix_requires_equal_and_distinct_runs(self):
        matrix = [dict(version=v, concurrency=mode, rounds=10, differences=0, non_global=0,
                       refresh={"baseline":"matched"})
                  for v in ("26.2.7.3", "26.8.3.1") for mode in ("default", "1", "2")]
        self.assertFalse(series_scope.check_runs(matrix, True))
        with self.assertRaises(AssertionError):
            series_scope.check_runs(matrix, False)
        for bad in (matrix[:3], matrix[:-1], matrix + [matrix[0]], matrix[:-1]+[matrix[3]],
                    matrix[:-1]+[dict(matrix[-1], rounds=9)]):
            with self.subTest(runs=bad), self.assertRaises(AssertionError):
                series_scope.check_runs(bad, True)

    def test_same_numbers_do_not_prove_the_scope(self):
        local = OWNER + ".Amounts"
        initial = dict(values=[[1,1,10], [2,2,20], [3,3,5]], labels=["East","West","South"],
                       ranges=[[local], [local], [OWNER+".ScopeProbe"]], internal=False)
        final = dict(initial, values=[[1,1,10], [-4.5,-4.5,37], [3,3,5]], labels=["East","Other","South"])
        record = dict(case="baseline/middle", iteration=0, cells=[37,-4.5,"Other"],
                      opened=initial, before=deepcopy(initial), after=deepcopy(final))
        self.assertEqual(series_scope.classify(record, False), "data/local_twice")
        with self.assertRaises(AssertionError):
            series_scope.classify(record, True)
        for stage in ("opened", "before", "after"):
            changed = deepcopy(record)
            changed[stage]["ranges"][0] = ["Amounts"]
            with self.subTest(stage=stage), self.assertRaises(AssertionError):
                series_scope.classify(changed, False)
        for stage in ("opened", "before", "after"):
            record[stage]["ranges"][2] = ["Places.ScopeProbe"]
        with self.assertRaises(AssertionError):
            series_scope.classify(record, False)


if __name__ == "__main__":
    unittest.main()
