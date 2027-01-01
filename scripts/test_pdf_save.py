"""Exercise interleaved requests and malformed PDF save evidence."""
import json
from pathlib import Path
import runpy
import unittest
from uuid import UUID


trace = runpy.run_path(str(Path(__file__).with_name("inspect-pdf-save.py")))
measurements = trace["measurements"]
correlate = trace["correlate"]
SAVE, RESTORE = (str(UUID(int=i)) for i in (1, 2))


def events(key=SAVE, failure=None):
    phases = trace["PHASES"]
    if failure:
        phases = phases[:phases.index(failure) + 1]
    writes = int("commit" in phases)
    log = [f'handlers::pdf: PDF revision request_id={key} restore={str(key == RESTORE).lower()} '
           f'phase="{step}" elapsed_us={i*10}' for i, step in
           enumerate(phases + ["failed" if failure else "done"])]
    db = " ".join(f"{name}_us=1" for name in trace["DB"])
    local = " ".join(f"local_{name}_us={writes}" for name in trace["LOCAL"])
    log.append(f"request_observability: HTTP request completed request_id={key} elapsed_us=105 "
               f"{db} local_writes={writes} local_write_us={3 * writes} {local} transaction_stage=\"pdf_revision\" "
               "transaction_finished=true transaction_elapsed_us=6")
    return log


def report(*records):
    annotations = [dict(type="pdf-revision", description=json.dumps(dict(
        request_id=key, operation=operation, client="api", elapsed_us=180, status=status
    ))) for key, operation, status in records]
    test = dict(projectName="ui-tests", results=[dict(annotations=annotations)])
    return dict(suites=[dict(specs=[dict(title="save", tests=[test])])])


class RevisionTests(unittest.TestCase):
    def test_interleaved_save_and_stale_restore(self):
        a, b = events(), events(RESTORE, "compare")
        rows = measurements(a[:2] + b[:1] + a[2:] + b[1:])
        correlate(rows, report((RESTORE, "restore", 409), (SAVE, "save", 200)))
        self.assertEqual(rows[SAVE]["phases_us"], dict.fromkeys(trace["PHASES"], 10))
        self.assertEqual(rows[SAVE]["outside_phases_us"], 15)
        self.assertEqual(rows[SAVE]["local_us"]["write_all"], 1)
        self.assertEqual(rows[RESTORE]["failed_phase"], "compare")
        self.assertNotIn("local_us", rows[RESTORE])
        self.assertNotIn("inspect", rows[RESTORE]["phases_us"])

    def test_failure_after_staging(self):
        row = measurements(events(failure="commit"))[SAVE]
        self.assertEqual(row["local_us"]["finish"], 1)
        self.assertEqual(row["failed_phase"], "commit")

    def test_broken_server_log(self):
        log = events()
        for bad in ([], log[1:], log[:-1], log[:-2] + log[-1:], log + log[-1:],
                    log[:3] + log[4:], log[:2] + log[1:]):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                measurements(bad)
        for old, new in [("restore=false", "restore=true"), ("elapsed_us=20", "elapsed_us=9"),
                         ("elapsed_us=105", "elapsed_us=89"), ("local_write_us=3", "local_write_us=5"),
                         ("local_prepare_us=1", "local_prepare_us=5"),
                         ("transaction_stage=\"pdf_revision\"", "transaction_stage=\"unknown\""),
                         ("transaction_elapsed_us=6", "transaction_elapsed_us=11"),
                         ("local_finish_us=1", ""), (SAVE, "no-id")]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                measurements("\n".join(log).replace(old, new, 1).splitlines())

    def test_unmatched_client(self):
        save = (SAVE, "save", 200)
        for records in [(), (save, save), ((RESTORE, "restore", 200),),
                        ((SAVE, "restore", 200),), ((SAVE, "save", 409),)]:
            with self.subTest(records=records), self.assertRaises(ValueError):
                correlate(measurements(events()), report(*records))


if __name__ == "__main__":
    unittest.main()
