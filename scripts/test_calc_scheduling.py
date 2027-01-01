"""Offline alignment checks, independent of ETW collection privileges."""
from copy import deepcopy
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from inspect_calc_scheduling import THREAD, analyze, server_events, thread_events, windows


ROW = dict(requestId="save", project="firefox", repeat=0, timeOrigin=1704067200000,
           driver=dict(pid=21, sent=dict(at=9.9, end=10, tid=12, switches=10,
                                         utcStart=10, utcEnd=10, utcUs=1704067200010000),
                       continued=dict(at=15, end=15, tid=12, switches=11,
                                      utcStart=15, utcEnd=15, utcUs=1704067200015000),
                       received=dict(at=20, end=20.1, tid=12, switches=12,
                                     utcStart=20, utcEnd=20, utcUs=1704067200020000)),
           delivery=dict(dispatchMs=[3, 4], requestMs=3, notificationMs=[3, 4],
                         thread=dict(switches=dict(toHeaders=2))))
EVENTS = [(0,21), (5,"running"), (11,"waiting"), (12,"wake"), (13,"running"),
          (17,"ready"), (19,"running"), (24,"waiting")]


def xml():
    rows = []
    for t, op, payload in [
        (0, 1, dict(ProcessId=21, TThreadId="0xC")),
        (4, 36, dict(NewThreadId=31, OldThreadId=8)),
        (5, 36, dict(NewThreadId=12, OldThreadId=31)),
        (11, 36, dict(NewThreadId=9, OldThreadId=12, OldThreadState=5)),
        (12, 50, dict(TThreadId=12)),
        (13, 36, dict(NewThreadId=12, OldThreadId=9)),
        (17, 36, dict(NewThreadId=31, OldThreadId=12, OldThreadState="Ready")),
        (19, 36, dict(NewThreadId=12, OldThreadId=31)),
        (24, 36, dict(NewThreadId=9, OldThreadId=12, OldThreadState="Waiting")),
    ]:
        data = "".join(f'<Data Name="{name}">{v}</Data>' for name,v in payload.items())
        rows.append(f'<Event><System><Provider Guid="{{{THREAD.upper()}}}"/><Opcode>{op}</Opcode>'
                    f'<TimeCreated SystemTime="2024-01-01T00:00:00.{t:03}0000Z"/></System>'
                    f'<EventData>{data}</EventData></Event>')
    return BytesIO(('<Events xmlns="http://schemas.microsoft.com/win/2004/08/events/event">'
                    + "".join(rows) + "</Events>").encode())


class Scheduling(unittest.TestCase):
    def test_xml(self):
        events = list(thread_events(xml(), windows(ROW)))
        self.assertEqual(events, EVENTS)
        report = analyze(ROW, events, 0)
        self.assertAlmostEqual(report["clockErrorMs"], .0005)
        for stage, times in (
            ("dispatch", dict(running=[.999,2.001], ready=[1,1], waiting=[1,1], unknown=[0,0])),
            ("notification", dict(running=[1,2.001], ready=[1.999,2], waiting=[0,0], unknown=[0,0])),
        ):
            for state, bounds in times.items():
                for value, expected in zip(report[stage+"Ms"][state], bounds, strict=True):
                    self.assertAlmostEqual(value, expected)

    def test_bounds(self):
        report = analyze(ROW, EVENTS, .25)
        for sample, expected in (
            (report["dispatchMs"]["running"], [.749, 2.501]),
            (report["notificationMs"]["running"], [.75, 2.501]),
            (report["notificationMs"]["ready"], [1.749, 2]),
        ):
            for value, expected_value in zip(sample, expected, strict=True):
                self.assertAlmostEqual(value, expected_value)
        unknown = [*EVENTS[:5], (17,"unknown"), *EVENTS[6:]]
        low, high = analyze(ROW, unknown, 0)["notificationMs"]["unknown"]
        self.assertAlmostEqual(low, 1.999)
        self.assertEqual(high, 2)

    def test_signed_offset_and_late_ack(self):
        for offset in [-850, 911]:
            row = deepcopy(ROW)
            for key in ("sent", "received", "continued"):
                row["driver"][key]["utcUs"] += offset
            row["driver"]["continued"].update(at=21, end=21, utcStart=21, utcEnd=21, utcUs=1704067200025000)
            shifted = [(at+offset/1000, action) for at, action in EVENTS]
            actual = analyze(row, shifted, .01)
            self.assertAlmostEqual(actual["utcOffsetMs"][0], offset/1000)
            self.assertAlmostEqual(actual["utcOffsetMs"][1], (offset+1)/1000)
            self.assertAlmostEqual(actual["clockErrorMs"], .0105)
            self.assertAlmostEqual(actual["notificationMs"]["ready"][0], 1.989)
        for change in [dict(utcUs=0), dict(utcStart=1), dict(utcUs=1704067200040000)]:
            row = deepcopy(ROW)
            row["driver"]["continued"].update(change)
            with self.assertRaises(ValueError):
                windows(row)

    def test_server(self):
        row = dict(ROW, mode="serial", trace={"elapsed_us": 3000})
        line = "2024-01-01T00:00:00.015000Z TRACE server: HTTP request completed request_id=save elapsed_us=3000"
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "server.log"
            path.write_text(line, encoding="utf8")
            self.assertEqual(server_events([("serial", path)], [row]), {"save": 1704067200015000})
            with self.assertRaisesRegex(ValueError, "Wrong server instance"):
                server_events([("parallel", path)], [row])
            with self.assertRaisesRegex(ValueError, "Duplicate PUT request ID"):
                server_events([("serial", path)], [row, row])
            for case in ("", line+"\nHTTP write interval", line+"\n"+line, line.replace("3000", "5000"), line.replace("015", "011"),
                         line.replace("015", "022"), line.replace("Z ", " ")):
                path.write_text(case, encoding="utf8")
                with self.assertRaises(ValueError):
                    server_events([("serial", path)], [row])

    def test_reject(self):
        for events in (EVENTS[:-1], EVENTS[1:], [(1,22), *EVENTS[1:]],
                       [*EVENTS[:4], (12.5,None), *EVENTS[4:]],
                       [*EVENTS[:4], (10,"wake"), *EVENTS[4:]],
                       [*EVENTS[:5], *EVENTS[7:]],
                       *(EVENTS[:i]+EVENTS[i+1:] for i in range(1,7))):
            with self.subTest(events=events), self.assertRaises(ValueError):
                analyze(ROW, events, 0)
        for error in (-1, float("nan"), float("inf")):
            with self.assertRaises(ValueError):
                analyze(ROW, EVENTS, error)
        with self.assertRaises(ValueError):
            windows(dict(ROW, delivery=dict(ROW["delivery"], requestMs=5)))
        with self.assertRaises(ValueError):
            windows(dict(ROW, delivery=dict(ROW["delivery"], thread=dict(switches=dict(toHeaders=1)))))
        no_count = dict(ROW, delivery=dict(ROW["delivery"], thread={}))
        self.assertIsNone(windows(no_count)["switches"])
        with self.assertRaises(ValueError):
            analyze(no_count, EVENTS, 0)


if __name__ == "__main__":
    unittest.main()
