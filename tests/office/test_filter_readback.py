"""Check descriptor replay independently of the installed Calc version."""
from copy import deepcopy
import unittest

from io import BytesIO
from unittest.mock import patch
from zipfile import ZipFile, ZipInfo

from verify_filters import check_saved_rows, check_sheet, filter_probe, fixture_data


def field(column, op, text, join="AND"):
    return dict(column=column, op=op, join=join, values=[[0, False, 0, text, 0]])


def date_sheet(epoch):
    # Fixed cell values from the two XLSX fixtures. The three matching
    # timestamps include leap day and a nonzero seconds component.
    values = [43861, 43890-1/1440, 44196+34220/86400, 43496] if epoch == 1904 else [
        45323, 45352-1/1440, 45658+34220/86400, 44958]
    criteria = [field(1, 2, "Later"), field(1, 0, "Later", "OR")]
    for date in ("2025-01-01 09:30:20", "2024-02-01 00:00:00", "2024-02-29 23:59:00"):
        criteria[0]["values"].append([0, True, 0, date, 0])
    return dict(sheet="Data", area=[0,0,1,10], inputs=values, opened=[3,4,6,8,9],
                refreshed=[3,4,6,8,9], cleared=list(range(2,12)), imported=criteria,
                reapplied=deepcopy(criteria), edits=[dict(values={"B3":values[0]-1}, visible=[4,6,8,9])])


class FilterReadback(unittest.TestCase):
    def test_portable_inputs(self):
        def inputs(platform):
            def entry(name):
                item = ZipInfo(name)
                item.create_system = platform
                return item

            with patch.object(filter_probe, "ZipInfo", entry):
                return dict(fixture_data())

        windows = inputs(0)
        self.assertEqual(len(windows), 23)
        self.assertEqual(windows, inputs(3))
        for name, raw in windows.items():
            if name.endswith("-original.xlsx"):
                self.assertEqual(raw, (filter_probe.FIXTURES / name.replace("-original", "")).read_bytes())

    def test_saved_visibility(self):
        raw = (filter_probe.FIXTURES / "filtered.xlsx").read_bytes()
        def check(replacement):
            output = BytesIO()
            with ZipFile(BytesIO(raw)) as original, ZipFile(output, "w") as changed:
                for name in original.namelist():
                    data = original.read(name)
                    if name == filter_probe.SHEET:
                        data = data.replace(b'hidden="1"', replacement)
                    changed.writestr(name, data)
            check_saved_rows(output.getvalue(), "filtered", "original")

        check(b'hidden="true"')
        for replacement in (b'hidden="false"', b'hidden="2"', b'hidden="1"/><row r="6"'):
            with self.assertRaises(AssertionError):
                check(replacement)

    def test_dates_are_checked_even_when_all_visible_rows_match(self):
        for epoch in (1900, 1904):
            family = f"grouped-{epoch}"
            self.assertEqual(check_sheet(family, "original", date_sheet(epoch)), {})
            for change in ("lost", "duplicate", "wrong minute", "date-like text"):
                with self.subTest(epoch=epoch, change=change):
                    sheet = date_sheet(epoch)
                    for phase in ("imported", "reapplied"):
                        terms = sheet[phase][0]["values"]
                        if change == "lost":
                            terms.pop()
                        elif change == "duplicate":
                            terms.append(terms[1])
                        elif change == "wrong minute":
                            terms[1][3] = "2025-01-01 09:31:20"
                        else:
                            terms.append([0, True, 0, "2024-02-01", 0])
                    diff = check_sheet(family, "original", sheet)
                    self.assertEqual(set(diff), {"import"})
                    self.assertNotEqual(diff["import"]["expected"], diff["import"]["imported"])

    def test_inconsistent_evidence_is_invalid(self):
        for change in ("epoch", "refresh", "type", "color", "join", "boolean", "missing edit", "row order"):
            with self.subTest(change=change):
                sheet = date_sheet(1904)
                if change == "epoch":
                    sheet["inputs"][0] += 1462
                elif change == "refresh":
                    sheet["reapplied"][0]["values"].pop()
                elif change == "boolean":
                    sheet["reapplied"][0]["values"][1][1] = 1
                elif change == "missing edit":
                    sheet["edits"].clear()
                elif change == "row order":
                    sheet["cleared"].reverse()
                else:
                    for phase in ("imported", "reapplied"):
                        item = sheet[phase][0]
                        if change == "join":
                            item["join"] = "OR"
                        else:
                            item["values"][1][0 if change == "type" else 4] = 1
                with self.assertRaises(AssertionError):
                    check_sheet("grouped-1904", "original", sheet)

    def test_missing_score_bounds_are_reported_separately(self):
        fields = [field(0,2,"East"), field(0,0,"East","OR")]
        row = dict(sheet="Data", area=[1,1,3,8], opened=[3,7,8,10], refreshed=[3,7,8,10],
                   imported=fields, reapplied=deepcopy(fields), cleared=[3,4,5,7,8,9,10],
                   edits=[dict(values={"C5":15}, visible=[3,5,7,8,10])])
        self.assertEqual(check_sheet("filtered", "original", row), {"import":"missing score bounds"})
        for phase in ("imported", "reapplied"):
            row[phase].extend([field(1,5,"10"), field(1,6,"30")])
        self.assertEqual(check_sheet("filtered", "original", row), {})
        for phase in ("imported", "reapplied"):
            row[phase][-1]["values"][0][1] = True
        with self.assertRaises(AssertionError):
            check_sheet("filtered", "original", row)


if __name__ == "__main__":
    unittest.main()
