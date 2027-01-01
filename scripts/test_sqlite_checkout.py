"""Test SQLite timeline correlation without requiring a Windows host."""
from pathlib import Path
import runpy
import unittest


inspect = runpy.run_path(str(Path(__file__).with_name("inspect-sqlite-checkout.py")))


def sample(time, **thread):
    worker = dict(tid=10, birth=5, cycles=32, pending=False, state="Ready")
    worker.update(thread)
    counts = dict(Reads=1, Writes=0, Other=0, ReadBytes=time*2, WriteBytes=0, OtherBytes=0)
    return dict(before_us=time, after_us=time+3, threads=[None, worker],
                io_before=counts, io_after=counts.copy())


class CheckoutTests(unittest.TestCase):
    record = dict(before_us=1000, after_us=1110, elapsed_us=100, worker_tid=10,
                  stages_us=[("blocking worker queue", 10), ("SQLite WAL setup", 80),
                             ("pool checkout completion", 10)], sample=0, deadline_s=3)

    def test_bounds_and_ambiguous_samples(self):
        # Possible WAL spans start between 1010 and 1020 and end between
        # 1090 and 1100. Count only complete observations within all spans.
        rows = [sample(1019), sample(1020), dict(sample(1030), partial=True),
                sample(1040, tid=9), sample(1060), sample(1087, pending=None, cycles=None),
                sample(1088), sample(1100)]
        row, = inspect["stage_samples"](self.record, rows)
        self.assertEqual((row["observations"], row["unknown"], row["ready_pairs"]), (3, 1, 1))
        self.assertEqual(row["process_io_delta"]["ReadBytes"], 134)
        self.assertEqual(row["pending_windows"], [])

    def test_single_observation_brackets_io(self):
        hit = sample(1040, state="Wait.Executive", pending=True)
        hit["io_after"].update(Writes=1, WriteBytes=4096)
        row, = inspect["stage_samples"](self.record, [hit])
        window, = row["pending_windows"]
        self.assertEqual(window["delta"]["WriteBytes"], 4096)
        self.assertEqual(window["delta"]["Writes"], 1)
        self.assertEqual(row["process_io_delta"], window["delta"])
        row, = inspect["stage_samples"](self.record, [dict(hit, io_before=None)])
        self.assertEqual((row["pending"], row["pending_windows"], row["process_io_delta"]), (1, [], {}))
        with self.assertRaisesRegex(AssertionError, "counter reversed"):
            list(inspect["stage_samples"](self.record, [hit, sample(1060)]))

    def test_worker_id_reuse_and_clock_jump(self):
        rows = [sample(1040), sample(1060, birth=7)]
        with self.assertRaisesRegex(AssertionError, "reused"):
            list(inspect["stage_samples"](self.record, rows))
        with self.assertRaisesRegex(AssertionError, "clock"):
            list(inspect["stage_samples"](dict(self.record, after_us=1099), rows))

    def test_control_is_required_and_isolated(self):
        samples = [dict(self.record, sample=i//2, deadline_s=3 if i%2==0 else 15,
                        started=1, peak=1, pid=6, worker_tid=10 if i==40 else 20,
                        exclusive_lock=i==40) for i in range(41)]
        trace = [sample(1030, pending=True), sample(1040, state="Wait.Executive")]
        report = dict(pid=6, samples=samples, trace_interval_ms=50, trace=trace)
        result = inspect["inspect"](report)
        self.assertEqual(result["measured"], [])
        self.assertEqual(result["exclusive_lock"][0]["pending"], 1)
        with self.assertRaises(AssertionError):
            inspect["inspect"](dict(report, pid=11))
        with self.assertRaisesRegex(AssertionError, "overlapping"):
            inspect["inspect"](dict(report, trace=[trace[0], sample(1031)]))
        with self.assertRaisesRegex(AssertionError, "deliberate lock"):
            inspect["inspect"](dict(report, trace=trace[:1]))


if __name__ == "__main__":
    unittest.main()
