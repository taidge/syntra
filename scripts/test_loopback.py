"""Exercise TCP correlation without opening sockets or requiring Windows."""
import json
from pathlib import Path
import runpy
import unittest


inspect = runpy.run_path(str(Path(__file__).with_name("inspect-loopback.py")))["inspect"]


def stamp(ms):
    return f"2026-01-01T00:00:00.{ms:03}0000Z"


def sample(ms, created=0, error=0):
    return dict(event="sample", utc=stamp(ms), tableEnd=stamp(ms+2), probeEnd=stamp(ms+4),
                observed=ms, bind=dict(error=error),
                instances={"51": dict(name="upload_transport_regressions-abc", created=stamp(created)),
                           "50": dict(name="syntra-server", created=stamp(0))})


def trace(*events):
    return inspect(map(json.dumps, [dict(event="start"), *events, dict(event="exit", code=0)]))


class LoopbackTests(unittest.TestCase):
    request = dict(event="transport", processId=51, requestStart=stamp(12),
                   requestFailed=stamp(15), utc=stamp(150), phase="bind", code=10055)

    def test_buffered_panic_and_reused_pid(self):
        result = trace(sample(1), sample(10, error=10055), sample(15),
                       sample(30, created=29), sample(150), self.request)
        self.assertEqual(result["bind_failures"], [3])
        self.assertEqual(result["concurrent"]["upload"], [2,3,4,5,6])
        failure, = result["transport"]
        self.assertEqual(failure["before"]["line"], 2)
        a, b = failure["during"]
        self.assertTrue(a["bind_overlap"] and a["table_overlap"])
        self.assertTrue(b["table_overlap"] and not b["bind_overlap"])
        self.assertIsNotNone(b["instance"])
        self.assertIsNone(failure["after"]["instance"])

    def test_health_failure_during_api_suite(self):
        api = sample(11)
        api["instances"]["51"]["name"] = "api_tests-abc"
        alone = sample(20)
        del alone["instances"]["50"]
        result = trace(api, alone, dict(self.request, action="health"))
        self.assertEqual(result["concurrent"], {"upload": [], "api": [2]})
        failure, = result["transport"]
        self.assertEqual(failure["request"]["action"], "health")
        during, = failure["during"]
        self.assertEqual(during["instance"]["name"], "api_tests-abc")

    def test_unobserved_request_and_untimed_error(self):
        request, unknown = trace(sample(1), self.request, dict(event="transport"),
                                 sample(19))["transport"]
        self.assertEqual(request["during"], [])
        self.assertEqual([request[k]["line"] for k in ("before","after")], [2,5])
        self.assertEqual(unknown["timing"], "unknown")

    def test_foreground_failure_survives_a_clean_bind_probe(self):
        rows = [dict(event="start"), sample(1), dict(event="exit", code=1)]
        self.assertEqual(inspect(map(json.dumps, rows))["exit_code"], 1)
        self.assertEqual(trace(sample(1))["exit_code"], 0)
        for broken in [rows + [sample(2)], rows + rows[-1:], rows[:-1] + [dict(event="exit")]]:
            with self.assertRaises(ValueError):
                inspect(map(json.dumps, broken))

    def test_bad_clocks_and_partial_or_combined_runs(self):
        for rows in ([sample(1)], [dict(event="start"), sample(3)],
                     [dict(event="start"), sample(1), dict(event="start"), dict(event="exit")]):
            with self.assertRaises(ValueError):
                inspect(map(json.dumps, rows))
        with self.assertRaises(ValueError):
            trace(sample(1), dict(self.request, requestFailed=stamp(5)))
        with self.assertRaises(ValueError):
            trace(dict(sample(1), tableEnd=stamp(10)), self.request)


if __name__ == "__main__":
    unittest.main()
