"""Verify correlation under reordered responses and incomplete evidence."""
import json
from pathlib import Path
import runpy
import unittest
from uuid import UUID

trace = runpy.run_path(str(Path(__file__).with_name("inspect-writer-save.py")))
verify = trace["verify"]


def evidence(version=4):
    log, events = [], []

    def record(kind, stage=None, **data):
        if kind != "edit":
            key = data["requestId"] = str(UUID(int=len(events)+1))
            line = (f"request_observability: HTTP request completed request_id={key} "
                    f"elapsed_us={len(events)+10} writer_wait_us=1 checkout_wait_us=2 sql_run_us=3")
            if stage:
                line += (f' transaction_stage="{stage}" transaction_finished=true'
                         ' transaction_begin_wait_us=2 transaction_elapsed_us=6')
            log.append(line)
        events.append(dict(type=kind, description=json.dumps(data)))

    record("registration", "registration", status=201)
    record("edit", start=20, version=3)
    record("version", received=32, version=3)
    record("save", "document_metadata", received=42, status=200)
    record("version", received=68, version=version)
    attempt = dict(retry=0, status="passed", annotations=events)
    test = dict(projectName="ui-tests", results=[attempt])
    return dict(specs=[dict(title="Writer columns distribute variable", tests=[test])]), log


class WriterSave(unittest.TestCase):
    def test_reordered_receipts(self):
        report, log = evidence()
        row, = verify(report, reversed(log))
        self.assertEqual((row["save_ms"], row["observed_ms"]), (22, 48))
        self.assertEqual([event["elapsed_us"] for event in row["events"]], [10, 12, 13, 14])

    def test_only_observed_linker_lifetimes_count(self):
        report, log = evidence()
        now = "2026-01-01T00:00:"
        def sample(start, end):
            return json.dumps(dict(event="sample", linkers=[
                dict(pid=9, created=now+start+"Z", seen=now+end+"Z")]))
        windows = trace["linker_windows"]([sample("01","03"), sample("01","05"), sample("08","10")])
        rows, = verify(report, [now+t+"Z "+line for t, line in zip(("02","04","06","09"), log)], windows)
        self.assertEqual([e["linkers_at_completion"] for e in rows["events"]], [[9],[9],[],[9]])
        with self.assertRaises(ValueError):
            trace["linker_windows"]([sample("05","01")])

    def test_write_intervals_include_failed_requests_and_match_the_monitor(self):
        key = str(UUID(int=9))
        other = str(UUID(int=10))
        base = (f"request_observability::write_trace: HTTP write interval request_id={key} "
                "status=503 count=2 truncated=false request_start_unix_us=1000 ")
        queue = base + "index=0 kind=writer_queue stage=blob_write_reservation offset_us=7 elapsed_us=19 success=true"
        tx = (base + "index=1 kind=transaction stage=blob_reservation worker_tid=42 offset_us=28 "
              "elapsed_us=25 connection_sequence=1 transaction_sequence=3 phase=write_commit_wait phase_elapsed_us=4")
        monitor = (f"SQLite transaction slow or failed request_id={key} connection_sequence=1 transaction_sequence=3 "
                   "transaction_stage=blob_reservation transaction_phase=write_commit_wait transaction_elapsed_us=25 "
                   "transaction_phase_elapsed_us=4 outcome=finished_slow report_delay_us=12")
        parse = trace["write_intervals"]
        rows = parse([tx, monitor.replace(key, other), queue, monitor])
        late = parse([tx, queue, monitor.replace("transaction_sequence=3", "transaction_sequence=4")])
        self.assertEqual(late[key]["unmatched_monitor"][0]["transaction"], 4)
        self.assertNotIn("monitor", late[key]["intervals"][1])
        wait, write = rows[key]["intervals"]
        self.assertEqual((wait["start_us"], wait["end_us"], write["phase_start_us"]), (1007, 1026, 1049))
        self.assertEqual((rows[key]["status"], write["worker_tid"], len(write["monitor"])), (503, 42, 1))
        for bad in ([tx,queue,monitor.replace("transaction_elapsed_us=25", "transaction_elapsed_us=26")],
                    [tx,queue,monitor.replace("blob_reservation","registration")], [tx], [queue, tx, tx], [tx, queue.replace("false","true")],
                    [tx.replace("phase_elapsed_us=4", "phase_elapsed_us=26"), queue],
                    [tx.replace("=1000", "=999"), queue], [tx, queue + " worker_tid=42"]):
            with self.assertRaises(ValueError):
                parse(bad)

    def test_writer_save_matches_each_queue_and_file(self):
        report, log = evidence()
        register, save = str(UUID(int=1)), str(UUID(int=4))
        log[2] += " local_writes=1 local_create_us=2 reserve_wait_us=0 finish_wait_us=1 commit_wait_us=0"
        def transaction(stage):
            return dict(kind="transaction", stage=stage, start_us=7, end_us=13, phase="write_commit_wait")
        def queue(name, t, duration=0):
            return dict(kind="writer_queue", stage=name, start_us=t, end_us=t+duration, success=True)
        entries = [queue("blob_write_reservation", 0), dict(kind="file_create", success=True, start_us=1, end_us=3),
                   queue("blob_write_finish", 4, 1), queue("document_metadata_commit", 6), transaction("document_metadata")]
        writes = {register:dict(status=201, intervals=[transaction("registration")]), save:dict(status=200, intervals=entries)}
        row, = verify(report, log, intervals=writes)
        self.assertEqual(row["events"][2]["intervals"], entries)
        for index in range(len(entries)):
            broken = dict(writes)
            broken[save] = dict(status=200, intervals=entries[:index]+entries[index+1:])
            with self.assertRaises(ValueError):
                verify(report, log, intervals=broken)

    def test_corrupt_or_missing_evidence(self):
        report, log = evidence()
        for lines in (log[1:], log + [log[2]], [log[0].replace("registration", "other"), *log[1:]],
                      [log[0].replace("wait_us=2 transaction", "wait_us=9 transaction"), *log[1:]]):
            with self.assertRaises(ValueError):
                verify(report, lines)
        with self.assertRaisesRegex(ValueError, "no version advance"):
            verify(*evidence(version=3))


if __name__ == "__main__":
    unittest.main()
