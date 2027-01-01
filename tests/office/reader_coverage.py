"""Audit registered reader checks. They measure sample coverage, not product support."""
from collections import Counter
from functools import cache
import hashlib
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parents[1] / "crates/export/tests/fixtures"
EXTRAS = {"openpyxl": "imported-standard.xlsx", "python-pptx": "imported-standard.pptx"}


def mutated_part(case):
    if "edit_workbook" in case:
        return case["edit_workbook"]
    if "swap_groups" in case:
        return case["swap_groups"]
    if "swap_effects" in case:
        return case["swap_effects"][0]
    if case["mutation"] == "remove_deletion":
        return "word/document.xml"
    return case["mutation"][0]


def file_digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify_readers(folder):
    manifest = HERE / "capabilities.json"
    registry = json.loads(manifest.read_bytes())
    report = json.loads((folder / "evidence.json").read_bytes())

    digest = cache(file_digest)

    assert report["result"] == "passed"
    assert report["manifest_sha256"] == digest(manifest)
    assert report["script_sha256"] == digest(FIXTURES.parent/"verify_office_readers.py")
    assert report["properties_validator_sha256"] == digest(HERE/"schema/properties.py")
    controls = []
    ids = [case["id"] for case in registry]
    expected = set(ids) | EXTRAS.keys()
    assert len(expected) == len(ids) + len(EXTRAS), "Duplicate capability ID"
    checks = Counter((r["id"].split(".")[0], r["operation"]) for r in registry)
    operations = {fmt: {} for fmt, _ in sorted(checks)}
    rows = report["cases"]

    def audit(entries):
        by_id = {entry["id"]: entry for entry in entries}
        assert len(by_id) == len(entries) and by_id.keys() == expected, "Missing, duplicate or extra reader record"
        for name, filename in EXTRAS.items():
            item = by_id[name]
            assert item["fixture"] == filename and item["check"] == "reader", name
            assert item["result"] == "passed" and item["sha256"] == digest(folder / filename), name
        for case in registry:
            name = case["id"]
            item = by_id[name]
            for key in ("operation", "module", "source", "check", "fixture"):
                assert item[key] == case[key], (name, key)
            assert item["result"] == "passed" and item["expected_corruption_detected"] is True, name
            assert item["mutated_part"] == mutated_part(case), name
            assert item["sha256"] == digest(folder / case["fixture"]), name
            source = case["source"]
            if source != "generated":
                original = FIXTURES / source
                copy = folder / source
                if source.startswith(("external-", "strict-", "strict.")):
                    assert item["source_sha256"] == digest(original), name
                else:
                    assert item["source_sha256"] == digest(copy), name
                    if original.is_file():
                        assert digest(copy) == digest(original), name
            else:
                assert "source_sha256" not in item, name

    audit(rows)
    # Mutate a single record without changing the run's top-level success.
    first = next(i for i, item in enumerate(rows) if "source_sha256" in item)
    for key, replacement in (
        ("id", rows[(first + 1) % len(rows)]["id"]),
        ("sha256", "0" * 64),
        ("source_sha256", "0" * 64),
        ("operation", ""),
        ("mutated_part", ""),
        ("result", "skipped"),
        ("expected_corruption_detected", False),
    ):
        changed = rows.copy()
        changed[first] = dict(rows[first], **{key: replacement})
        try:
            audit(changed)
        except AssertionError:
            controls.append("reader-" + key)
        else:
            raise AssertionError(f"Accepted incorrect reader {key}")
    passed = Counter((r["id"].split(".")[0], r["operation"]) for r in rows
                     if r["check"] != "reader" and r["result"] == "passed" and r["expected_corruption_detected"])
    assert passed == checks
    for (fmt, operation), total in sorted(checks.items()):
        operations[fmt][operation] = {"passed": passed[fmt, operation], "registered": total}
    totals = {fmt: {"passed": sum(group["passed"] for group in values.values()),
                    "registered": sum(group["registered"] for group in values.values())}
              for fmt, values in operations.items()}
    return dict(scope="Registered independent-reader checks with corruption controls",
                formats=totals, operations=operations, extra_readers=sorted(EXTRAS)), controls

def verify(folder):
    # A new reader run invalidates both LibreOffice phases, even when the
    # Office files themselves have not changed. Diagnose all stale links at once.
    calc = json.loads((folder / "calc-evidence.json").read_bytes())
    printed = json.loads((folder / "print-evidence.json").read_bytes())
    impress = json.loads((folder / "impress-pages.json").read_bytes())
    readers = file_digest(folder / "evidence.json")
    expected = {"calc": readers, "calc-print": readers,
                "calc-input": file_digest(folder / "calc-evidence.json"), "impress": readers}
    actual = {"calc": calc.get("reader_report_sha256"),
              "calc-print": printed.get("inputs", {}).get("evidence.json"),
              "calc-input": printed.get("inputs", {}).get("calc-evidence.json"),
              "impress": impress.get("reader_sha256")}

    def stale(links):
        return [name for name, value in expected.items() if links.get(name) != value]

    invalid = stale(actual)
    if invalid:
        phases = sorted({name.split("-")[0] for name in invalid})
        raise AssertionError(f"Stale evidence {invalid}. Rerun " + " and ".join(f"--phase {p}" for p in phases))
    controls = []
    for name in actual:
        assert stale({**actual, name: "0" * 64}) == [name]
        controls.append("reader-link-" + name)

    summary, reader_controls = verify_readers(folder)
    return summary, controls + reader_controls


if __name__ == "__main__":
    import sys
    if not __debug__:
        raise RuntimeError("Reader checks require assertions")
    summary, controls = verify_readers(Path(sys.argv[1]))
    print(summary["formats"], len(controls), "rejected report mutations")
