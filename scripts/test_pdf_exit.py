"""Regression checks for the Windows PDF process observer, runnable on any host."""
from io import BytesIO
import json
from zipfile import ZipFile
from pathlib import Path
import runpy
import unittest


observer = runpy.run_path(str(Path(__file__).with_name("inspect-pdf-exit.py")))


class PrintExitTests(unittest.TestCase):
    @staticmethod
    def permit_log():
        # Two real transfers, then a waiter while both pools are full.
        events = [(1, "admitted"), (2, "admitted"), (3, "admitted"), (4, "admitted"),
                  (5, "queued"), (1, "retired"), (5, "admitted"), (2, "retired"),
                  (9, "admitted"), (10, "queued"), (11, "queued"), (11, "expired"),
                  (3, "released"), (10, "admitted"), (1, "released"), (2, "released"),
                  (4, "released"), (5, "released"), (9, "released"), (10, "released")]
        lines = [f'PDF permit sequence={i} ns={i*100} slot_id={slot} action="{action}"'
                 for i, (slot, action) in enumerate(events, 1)]
        rows = [dict(slot_id=k, browser_pid=k+10) for k in (1,2,3,4,5,9,10)]
        for r in rows[:2]:
            r["retired_ms"] = 0
        rows.append(dict(slot_id=11, event="capacity_timeout"))
        return lines, rows

    def test_workspace_removal_follows_slot_even_when_logs_arrive_late(self):
        lines, rows = self.permit_log()
        event = "PDF workspace cleanup slot_id=3 cleanup_ms=2040"
        data = observer["permits"]([event, *lines], rows)
        self.assertEqual(data["workspace_cleanup_ms"], {3: 2040})
        for invalid in (event, event.replace("=3 ", "=11 "), event.replace("=3 ", "=999 ")):
            with self.assertRaisesRegex(ValueError, "[Ww]orkspace cleanup"):
                observer["permits"]([*lines, event, invalid], rows)

    def test_signalled_success_releases_running_capacity_until_profile_removal(self):
        lines, rows = self.permit_log()
        rows[0].pop("retired_ms")
        rows[0]["exited_ok"] = True
        event = "PDF workspace cleanup slot_id=1 cleanup_ms=219 retries=3 removed=true"
        report = observer["permits"]([*lines, event], rows)
        self.assertEqual(report["workspace_retries"], {1: 3})
        self.assertEqual(report["failed_cleanup"], [])
        self.assertEqual(report["transfers"], 2)
        for invalid in (event.replace("=3 ", "=7 "), event.replace("true", "unknown")):
            with self.assertRaisesRegex(ValueError, "workspace cleanup"):
                observer["permits"]([*lines, invalid], rows)
        rows[0]["exited_ok"] = False
        with self.assertRaisesRegex(ValueError, "retired"):
            observer["permits"](lines, rows)

    def test_probe_cleanup_uses_slot_even_when_a_pid_is_reused(self):
        def event(slot, phase):
            return (f'2026-01-01T12:00:01Z print_probe{{fixture="variable-soft" phase="{phase}"}}: '
                    f'pdf_renderer: PDF browser exited prepare_ms=0 spawn_ms=1 slot_id={slot} '
                    'browser_pid=42 exit_ms=733')
        lines = ["PDF workspace cleanup slot_id=2 cleanup_ms=111", event(1, "original"),
                 event(2, "reopened"), "PDF workspace cleanup slot_id=1 cleanup_ms=0"]
        results = observer["summarize"](iter(lines), [])
        self.assertEqual([(r["phase"], r["workspace_cleanup_ms"]) for r in results],
                         [("original", 0), ("reopened", 111)])

    def test_permit_sequence_resolves_sub_millisecond_overlap_after_delayed_logs(self):
        lines, rows = self.permit_log()
        data = observer["permits"](reversed(lines), rows)
        self.assertEqual(data["peak_held"], 6)
        self.assertEqual(data["transfers"], 2)
        self.assertEqual(data["timeouts"], 1)
        self.assertEqual(data["joint_full_ns"], 500)
        self.assertEqual(data["queued_joint_full_ns"], 300)
        self.assertEqual(data["joint_windows"][2], dict(
            start_ns=1100, end_ns=1200, active=[3,4,5,9], retired=[1,2], queued=[10,11]))

    def test_promote_oldest_live_success_only_when_a_retired_slot_is_released(self):
        actions = [(1,"admitted"), (1,"retired"), (3,"admitted"), (3,"retired"),
                   (5,"admitted"), (5,"standby"), (7,"admitted"), (7,"standby"),
                   (9,"admitted"), (9,"standby"), (7,"released"),
                   (1,"released"), (5,"promoted"), (3,"released"), (9,"promoted"),
                   (9,"released"), (5,"released")]
        rows = [dict(slot_id=i, browser_pid=i+100, published_code=0) for i in (1,3,5,7,9)]
        for row in rows[:2]:
            row["retired_ms"] = 1

        def replay(steps):
            lines = [f'PDF permit sequence={i} ns={i} slot_id={k} action="{action}"'
                     for i,(k,action) in enumerate(steps,1)]
            return observer["permits"](lines, rows)

        record = replay(actions)
        self.assertEqual((record["transfers"], record["promotions"]), (4, 2))
        for replacement in ([], [(9,"promoted")], [(7,"promoted")]):
            with self.assertRaises(ValueError):
                replay(actions[:12] + replacement + actions[13:])
        rows[2]["published_code"] = 1
        with self.assertRaises(ValueError):
            replay(actions)

    def test_print_gate_requires_every_ticket_its_own_bytes_and_measured_contention(self):
        from tempfile import TemporaryDirectory
        import pymupdf
        verify = observer["verify_prints"]
        with TemporaryDirectory() as root:
            directory = Path(root)
            attempts = []
            for n in range(96):
                name = f"Print{n:03}"
                attempts.append(dict(ticket=name, capacity_ms=n, workspace_removed=True, exited_ok=True))
                with pymupdf.open() as document:
                    document.new_page().insert_text((80, 80), name)
                    document.save(directory/(name + ".pdf"))
            trial = dict(timeouts=0, queued_joint_full_ns=10, out_of_order=0)
            retry = dict(ticket="Print001", stop_ms=2500, restart=True, capacity_ms=25)
            verify(directory, [retry, *attempts], trial)
            self.assertEqual(len(trial["prints"]), 96)
            self.assertEqual(trial["restarts"], 1)
            for failed in (dict(retry, workspace_removed=True), dict(retry, workspace_removed=False)):
                with self.assertRaisesRegex(ValueError, "workspace cleanup"):
                    verify(directory, [failed, *attempts], trial.copy())
            with self.assertRaisesRegex(ValueError, "workspace cleanup"):
                verify(directory, [dict(ticket="Print000", exited_ok=True), *attempts[1:]], trial.copy())
            with self.assertRaisesRegex(ValueError, "successful browser"):
                verify(directory, [dict(attempts[0], exited_ok=False), *attempts[1:]], trial.copy())
            for bad in (attempts[:-1], [*attempts, attempts[0]], [retry, retry, *attempts]):
                with self.assertRaises(ValueError):
                    verify(directory, bad, trial.copy())
            with self.assertRaisesRegex(ValueError, "bypassed"):
                verify(directory, attempts, dict(trial, out_of_order=1))
            with self.assertRaisesRegex(ValueError, "No measured queue"):
                verify(directory, attempts, dict(trial, queued_joint_full_ns=0))
            (directory/"Print015.pdf").write_bytes((directory/"Print014.pdf").read_bytes())
            with self.assertRaisesRegex(ValueError, "Print015"):
                verify(directory, attempts, trial.copy())

    def test_queue_expiry_in_pool_has_a_slot_and_no_pid(self):
        logs = ['2026-01-01T00:00:00Z WARN pdf_renderer::pool: PDF browser capacity timeout capacity_ms=0 slot_id=1',
                'DEBUG pdf_renderer::pool: PDF permit sequence=1 ns=0 slot_id=1 action="expired"']
        row, = observer["summarize"](logs, ())
        self.assertEqual(row["slot_id"], 1)
        self.assertNotIn("browser_pid", row)
        self.assertEqual(observer["permits"](logs, [row])["timeouts"], 1)

    def test_an_arrival_after_release_cannot_pass_a_woken_waiter(self):
        steps = [(1,"admitted"), (2,"admitted"), (3,"admitted"), (4,"admitted"),
                 (5,"queued"), (1,"released"), (7,"queued"), (5,"admitted"),
                 (2,"released"), (7,"admitted"), (5,"released"), (7,"released"),
                 (3,"released"), (4,"released")]
        rows = [dict(slot_id=i,browser_pid=i) for i in (1,2,3,4,5,7)]
        def overtaken():
            logs = [f'PDF permit sequence={i} ns={i} slot_id={k} action="{action}"'
                    for i,(k,action) in enumerate(steps, 1)]
            return observer["permits"](logs, rows)["out_of_order"]
        self.assertEqual(overtaken(), 0)
        steps[7], steps[9] = steps[9], steps[7]
        self.assertEqual(overtaken(), 1)

    def test_permit_replay_rejects_impossible_or_incomplete_lifetimes(self):
        lines, rows = self.permit_log()
        for corrupt in ([], lines[1:], lines[:-1], [*lines, lines[4]],
                        [line.replace("ns=700 ", "ns=450 ") for line in lines],
                        [line.replace('slot_id=5 action="queued"', 'slot_id=5 action="admitted"') for line in lines],
                        [line.replace('slot_id=1 action="released"', 'slot_id=2 action="released"') for line in lines],
                        [line.replace('action="expired"', 'action="admitted"') for line in lines]):
            with self.assertRaises(ValueError):
                observer["permits"](corrupt, rows)
        for invalid in (rows[:-1], [*rows, rows[-1]], [dict(slot_id=1), *rows[1:]]):
            with self.assertRaises(ValueError):
                observer["permits"](lines, invalid)

    def test_print_probes_distinguish_two_prints_of_the_same_file(self):
        for phase in ("original", "reopened"):
            line = ('2026-12-28T03:40:06.822690Z INFO print_probe{fixture="body-short" phase="' + phase +
                    '"}: syntra_server::services::pdf_renderer: PDF browser exited prepare_ms=12 '
                    'spawn_ms=9 browser_pid=27 receipt_ms=740 exit_ms=900')
            row, = observer["summarize"]([line], [])
            self.assertEqual((row["fixture"], row["phase"]), ("body-short", phase))
            self.assertEqual(row["reported_utc"], "2026-12-28T03:40:06.822690+00:00")
            self.assertEqual(row["started_utc"], "2026-12-28T03:40:05.922+00:00")

    def test_thread_snapshots_are_disjoint(self):
        snapshots = [{"Ready":1}, {"Ready":2, "Wait.Unknown":3}, {}, {"Wait.Executive":1},
                     {"Running":1}, {"Ready":0, "Wait.UserRequest":1}]
        rows = [dict(threads=states, age_ms=i*10, cpu_ms=i) for i, states in enumerate(snapshots)]
        rows.append(dict(threads={"Ready":1}, partial=True))
        result = observer["activity"](rows)
        self.assertEqual(result["thread_states"], dict(ready_only=1, ready_mixed=1, empty=1,
                                                       waiting_only=2, other=1))
        self.assertEqual((result["samples"], result["usable"], result["span_ms"], result["cpu_ms"]),
                         (7,6,50,5))
        self.assertNotIn("read_bytes", result)

    def test_thread_queries_handle_missing_samples_and_tid_reuse(self):
        def ready(cycles, pending=False, birth=100):
            return dict(threads={"Ready":1}, detail=[dict(tid=1, birth=birth, state="Ready",
                                                          cycles=cycles, pending=pending)])
        rows = [ready(10), ready(10, True), ready(11), ready(1, birth=101),
                ready(None), ready(1, None), dict(threads={"Ready":1}, detail=[None]),
                ready(1), dict(ready(2), partial=True), ready(1), dict(threads={}, detail=[])]
        self.assertEqual(observer["thread_activity"](rows), dict(
            clear=6, pending=1, unknown=2, unavailable=1, ready=8, ready_pending=1,
            ready_unknown=1, ready_static=1, ready_progress=1))
        self.assertEqual(observer["thread_activity"]([dict(threads={"Ready":1})]), {})

    def test_ready_span_ends_at_progress_pending_or_a_missing_observation(self):
        def sample(t, cycles=1, pending=False, birth=42):
            return dict(age_ms=t, threads={"Ready":1},detail=[
                dict(tid=5, birth=birth, state="Ready",cycles=cycles,pending=pending)])
        for gap in (sample(210,2),sample(210,pending=True),sample(210,pending=None),
                    sample(210,birth=54),sample(210,cycles=None),dict(sample(210),partial=True),
                    dict(sample(210),detail=[None])):
            result = observer["thread_activity"]([sample(0),sample(200),gap,sample(320),sample(450),sample(640)])
            self.assertEqual(result["longest_ready_unchanged"],
                             dict(tid=5,birth=42,first_ms=320,last_ms=640,span_ms=320,samples=3))

    def test_trace_distinguishes_document_timeouts_without_a_write_receipt(self):
        buf = BytesIO()
        body = json.dumps({"error": {"message": "PDF rendering timed out after PDF trailer while waiting for browser exit"}})

        def entry(path, content):
            return json.dumps({"snapshot": {
                "startedDateTime": "2026-01-01T12:00:00Z", "time": 35002,
                "request": {"method": "POST", "url": path},
                "response": {"status": 400, "content": content},
            }})

        with ZipFile(buf, "w") as archive:
            archive.writestr("resources/error.json", body)
            archive.writestr("0.network", "\n".join([
                entry("/export/docx", {"text": body}),
                entry("/export/pdf", {"text": "no response"}),
                entry("/export/pdf", {"text": '{"error":{"message":"before PDF output"}}'}),
                entry("/export/pdf", {"_file": "resources/error.json"}),
                entry("/export/pdf", {"text":json.dumps({"error": {
                    "message":"PDF rendering timed out at the document deadline"}})}),
            ]))
        cases = list(observer["failed_prints"](buf, []))
        self.assertEqual(cases, [
            dict(format="pdf", started_utc="2026-01-01T12:00:00Z", duration_ms=35002, timeout=t, request_id=None, candidates=[])
            for t in ("trailer","document")])
        buf.seek(0)
        queued = dict(started_utc="2026-01-01T12:00:32Z", timeout_ms=3000)
        before, after = observer["failed_prints"](buf, [queued])
        self.assertEqual(before["candidates"], [])
        self.assertEqual(after["candidates"], [dict(queued, offset_ms=32000, deadline_ms=35000)])

    def test_simultaneous_requests_only_match_their_own_probes_and_retries(self):
        a, b = ("7d04e1a3-1d0b-4cb4-b612-f39844d011f"+digit for digit in "12")
        def logged(pid, identity, elapsed, duration):
            kind = "html" if identity == b else "pdf"
            span = f"{kind}_export{{request_id={identity}}}: " if identity else ""
            return (f"2026-01-01T12:00:{elapsed:02}Z {span}pdf_renderer: PDF browser stopped "
                    f"prepare_ms=0 spawn_ms=10 browser_pid={pid} receipt_ms=100 "
                    f"timeout_ms=35000 exit_ms={duration}")
        rows = list(observer["summarize"]([
            logged(22,b,35,32000),logged(11,a,47,47000),logged(21,b,3,3000),
            logged(12,a,35,32000),logged(44,None,35,35000)], []))
        trace = BytesIO()
        with ZipFile(trace, "w") as archive:
            archive.writestr("0.network", "\n".join(json.dumps({"snapshot":{
                "startedDateTime":"2026-01-01T12:00:00Z","time":35001,
                "request":{"method":"POST","url":"/export/html" if ids == [b] else "/export/pdf"},
                "response":{"status":400, "headers":[{"name":"X-Request-ID","value":v} for v in ids],
                            "content":{"text":json.dumps({"error":{
                                "message":("HTML" if ids == [b] else "PDF")+" rendering timed out at the document deadline"}})}}
            }}) for ids in ([a],[b],[],[a,b],["unmatched"])))
        found = list(observer["failed_prints"](trace,rows))
        self.assertEqual([row["request_id"] for row in found], [a,b,None,None,"unmatched"])
        self.assertEqual([[x["browser_pid"] for x in r["candidates"]] for r in found],
                         [[11,12],[21,22],[],[],[]])

        self.assertEqual(found[0]["intervals"]["after_receipt_ms"], 34901)
        for row in found[2:]:
            self.assertNotIn("intervals", row)

    def test_span_number_cannot_supply_a_missing_browser_pid(self):
        line = ("2026-01-01T12:00:35Z DEBUG probe{browser_pid=8}: "
                "pdf_renderer: PDF browser exited prepare_ms=1 exit_ms=4")
        with self.assertRaisesRegex(ValueError, "without browser_pid"):
            list(observer["summarize"]([line], []))

    def test_writer_layout_ids_distinguish_html_preview_and_other_workers(self):
        ids = ["9a5dfffa-d01a-47d9-b8fd-2f8d91a74b75", "9aba7f35-9bc9-4147-aa77-b35ab873b713",
               "fcf1180f-8bdf-4bcf-bb7f-82b42fe649fd"]
        prefix = "2026-01-01T12:00:35Z DEBUG "
        event = "pdf_renderer: PDF browser stopped prepare_ms=5 browser_pid={} receipt_ms=700 exit_ms=35000"
        log = [prefix + f"writer_layout{{request_id={key}}}: " + event.format(i+1)
               for i, key in enumerate(ids)]
        log.append(prefix + "print_probe{request_id=92abc}: " + event.format(4))
        rows = list(observer["summarize"](log, []))
        self.assertEqual([r.get("request_id") for r in rows], [*ids, None])
        trace = BytesIO()
        with ZipFile(trace, "w") as archive:
            for i, (kind, message) in enumerate([
                ("html", "HTML rendering timed out at the document deadline"),
                ("note-preview", "NOTE-PREVIEW rendering timed out at the document deadline"),
                ("note-preview", "PDF rendering timed out after PDF trailer while waiting for browser exit"),
            ]):
                path = "export/html" if not i else "note-preview?expected_version=12"
                archive.writestr(str(i)+".network", json.dumps({"snapshot":{
                    "startedDateTime":"2026-01-01T12:00:00Z", "time":35000,
                    "request":{"method":"POST","url":"/documents/doc/"+path},
                    "response":{"status":400, "headers":[{"name":"x-request-id","value":ids[i]}],
                                "content":{"text":json.dumps({"error":{"message":kind+" [layout] "+message}})}}
                }}))
        results = list(observer["failed_prints"](trace, rows))
        self.assertEqual([(r["format"], r["timeout"], [a["browser_pid"] for a in r["candidates"]])
                          for r in results], [("html","document",[1]), ("note-preview","document",[2]),
                                               ("note-preview","trailer",[3])])

    def test_restart_and_published_exit_overlap_only_once(self):
        # First child stops at 5s, replacement publishes success at 23s,
        # third child is killed after the response. All handles outlive it.
        rows = [
            dict(offset_ms=0, receipt_ms=2000, stop_ms=5000, kill_return_ms=5100,
                 exit_ms=46000, deferred=True),
            dict(offset_ms=5200, receipt_ms=1800, published_ms=17800,
                 exit_ms=33000, deferred=True),
            dict(offset_ms=23500, receipt_ms=2500, stop_ms=11510,
                 kill_return_ms=11511, exit_ms=18000, deferred=True),
        ]
        self.assertEqual(observer["deadline_intervals"](rows[::-1], 35000),
                         dict(after_receipt_ms=28000, deferred_ms=29900,
                              overlap_ms=25000, deferred_after_response_ms=11000))

    def test_missing_receipt_and_foreground_reaping_do_not_imply_background_wait(self):
        rows = [dict(offset_ms=200, stop_ms=3500, kill_return_ms=3510, exit_ms=4000),
                dict(offset_ms=-40, receipt_ms=10, exit_ms=120)]
        self.assertEqual(observer["deadline_intervals"](rows, 35000),
                         dict(after_receipt_ms=80, deferred_ms=0, overlap_ms=0,
                              deferred_after_response_ms=0))
        with self.assertRaisesRegex(ValueError, "Reversed"):
            observer["deadline_intervals"]([dict(rows[0], receipt_ms=3600)], 35000)

    def test_timeout_without_a_process_has_its_own_queue_interval(self):
        request = "8bf028b0-972c-4f50-922e-52e081351079"
        prefix = "2026-01-01T12:00:35.005Z WARN "
        log = [prefix + f"pdf_export{{request_id={key}}}: pdf_renderer: "
               f"PDF browser capacity timeout capacity_ms={ms}" for key,ms in
               ((request, 21005), (request[::-1], 18005))]
        rows = list(observer["summarize"](log, []))
        self.assertEqual(len(rows),2)
        self.assertNotIn("browser_pid",rows[0])
        stream = BytesIO()
        with ZipFile(stream,"w") as archive:
            archive.writestr("a.network","\n".join(json.dumps({"snapshot":{
                "startedDateTime":"2026-01-01T12:00:00Z", "time":35000,
                "request":{"method":"POST","url":"/export/pdf"},
                "response":{"status":400, "headers":[{"name":"x-request-id","value":request}],
                            "content":{"text":json.dumps({"error":{"message":
                                "PDF rendering timed out "+reason}})}}
            }}) for reason in ("at the document deadline","waiting for browser capacity")))
        results = list(observer["failed_prints"](stream, rows))
        self.assertEqual([r["timeout"] for r in results], ["document","capacity"])
        for result in results:
            self.assertEqual(result["candidates"], [])
            self.assertEqual(result["capacity_timeout"]["capacity_ms"],21005)
            self.assertEqual(result["pool"]["queue_ms"],21000)
            self.assertEqual(result["pool"]["full_ms"],0)
        with self.assertRaisesRegex(ValueError,"Duplicate PDF capacity"):
            list(observer["failed_prints"](stream,rows+rows))

        summary = observer["pool_summary"](rows)
        self.assertEqual((summary["peak_queued"],summary["peak_active"],summary["peak_retired"]),(2,0,0))
        self.assertEqual((summary["launches"],summary["timeouts"],summary["queue_ms"]),(0,2,21005))

    def test_joint_capacity_distinguishes_an_actual_waiter_and_ignores_impossible_overlap(self):
        start = "2026-01-01T12:00:00Z"
        later = "2026-01-01T12:00:00.100Z"
        rows = [dict(started_utc=start, browser_pid=i, exit_ms=800, deferred=True,
                     published_ms=50, retired_ms=100) for i in (1, 2)]
        rows.extend(dict(started_utc=later, browser_pid=i, exit_ms=900) for i in range(3, 7))
        rows.append(dict(event="capacity_timeout", reported_utc="2026-01-01T12:00:00.800Z",
                         request_id="waiter", capacity_ms=300))
        pool = observer["pool_occupancy"]
        result = pool(rows[::-1], None, start, 1000)
        self.assertEqual((result["peak_held"],result["joint_full_ms"],result["queued_joint_full_ms"]),(6,700,300))
        self.assertEqual(result["joint_windows"], [
            dict(start_ms=100, end_ms=500, queued=0, holders=[3,4,5,6], retired=[1,2]),
            dict(start_ms=500, end_ms=800, queued=1, holders=[3,4,5,6], retired=[1,2])])
        self.assertEqual(pool(rows, "other", start, 1000)["queued_joint_full_ms"],0)
        over = pool(rows + [dict(rows[0], browser_pid=7)], None, start, 1000)
        self.assertEqual((over["joint_full_ms"],over["queued_joint_full_ms"],over["inconsistent_ms"]),(0,0,700))

    def test_transfer_releases_only_the_active_permit_after_publication(self):
        line = ("2026-01-01T12:00:01Z INFO pdf_renderer: PDF browser exited prepare_ms=1 "
                "spawn_ms=2 browser_pid=10 receipt_ms=100 published_ms=200 published_code=0 "
                "retired_ms=230 wait_start_ms=250 exit_ms=1000 deferred=true")
        row, = observer["summarize"]([line], [])
        rows = [dict(row,browser_pid=i) for i in range(2)]
        rows.extend({k:v for k,v in dict(row,browser_pid=i).items() if k!="retired_ms"} for i in (2,3))
        pool = observer["pool_occupancy"](rows,"other",row["started_utc"],1000)
        self.assertEqual(pool["full_ms"],230)
        self.assertEqual(pool["full_cleanup_ms"],30)
        self.assertEqual(pool["retired_full_ms"],770)
        # Both pools reached their maximum, but never at the same time.
        self.assertEqual(pool["peak_held"], 4)
        self.assertEqual(pool["joint_full_ms"], 0)
        self.assertFalse(pool["joint_windows"])
        summary = observer["pool_summary"](rows)
        self.assertEqual((summary["transfers"],summary["max_retired_ms"]),(2,770))
        self.assertEqual((summary["peak_active"],summary["peak_retired"]),(4,2))
        self.assertEqual(pool["inconsistent_ms"],0)
        overflow = observer["pool_occupancy"](rows+[dict(row,browser_pid=7)],"other",row["started_utc"],1000)
        self.assertEqual(overflow["inconsistent_ms"],1000)
        for invalid in [line.replace("code=0","code=1"),line.replace("retired_ms=230","retired_ms=199"),
                        line.replace("retired_ms=230","retired_ms=251"),line.replace("published_ms=200 ","")]:
            with self.assertRaisesRegex(ValueError,"permit transfer"):
                list(observer["summarize"]([invalid],[]))

    def test_capacity_counts_only_recorded_waits_and_clips_concurrent_cleanup(self):
        origin = "2026-01-01T12:00:00Z"
        def holder(pid, **flags):
            return dict(started_utc=origin, request_id="other", browser_pid=pid,
                        exit_ms=1700, deferred=True, **flags)
        rows = [holder(1, published_ms=300), holder(2, kill_return_ms=200),
                holder(3, kill_return_ms=100), holder(4, published_ms=500)]
        # The fifth process successfully acquired its slot after the response.
        rows.append(dict(started_utc="2026-01-01T12:00:02Z", request_id="own",
                         browser_pid=1, capacity_ms=1600, exit_ms=700))
        pool = observer["pool_occupancy"]
        result = pool(rows[::-1], "own", origin, 1400)
        self.assertEqual(result["queue_ms"], 1000)
        self.assertEqual(result["queued_full_ms"], 1000)
        self.assertEqual(result["full_ms"], 1400)
        self.assertEqual(result["queued_full_cleanup_ms"], 900)
        window, = result["cleanup_windows"]
        self.assertEqual((window["start_ms"],window["end_ms"]), (500,1400))
        self.assertEqual([h["reason"] for h in window["holders"]], ["published","kill","kill","published"])
        self.assertEqual(pool(rows, "other", origin, 1400)["queue_ms"], 0)
        self.assertEqual(pool(rows[1:], "own", origin, 1400)["full_ms"], 0)
        overlap = pool(rows+[holder(5, published_ms=100)], "own", origin, 1400)
        self.assertEqual((overlap["inconsistent_ms"],overlap["full_ms"]), (1400,0))
        for invalid in (dict(rows[0],published_ms=1701),dict(rows[0],capacity_ms=-1)):
            with self.assertRaisesRegex(ValueError,"Invalid PDF permit"):
                pool([invalid], "other", origin, 1400)

    def test_deadline_accounts_for_deferred_reaping_and_keeps_concurrent_matches(self):
        def logged(pid, end, duration, timeout):
            return (f"2026-01-01T12:00:{end:02}Z pdf_renderer: PDF browser stopped prepare_ms=0 "
                    f"spawn_ms=10 browser_pid={pid} receipt_ms=800 exit_ms={duration} timeout_ms={timeout}")

        # Log order and PID order differ from the print order.
        log = [logged(11,48,43000,30000), logged(12,12,12000,35000),
               logged(13,10,4000,35000), logged(14,37,15000,13000)]
        attempts = list(observer["summarize"](log, []))
        candidates = observer["deadline_candidates"]("2026-01-01T12:00:00Z",35002,attempts)
        self.assertEqual([(x["browser_pid"],x["offset_ms"],x["deadline_ms"]) for x in candidates],
                         [(12,0,35000),(11,5000,35000),(14,22000,35000)])
        self.assertEqual(observer["deadline_candidates"]("2026-01-01T12:00:01Z",35002,attempts), [])

    def test_exit_timestamp_can_precede_a_stop_request_with_an_unsignalled_handle(self):
        log = ["2026-01-01T12:00:03Z pdf_renderer: PDF browser stopped prepare_ms=0 spawn_ms=10 "
               "browser_pid=42 receipt_ms=100 stop_ms=800 kill_return_ms=820 exit_ms=3000"]
        rows = [dict(event="start", pid=42, utc="2026-01-01T12:00:00Z")]
        for age, code in [(300,259),(600,259),(700,None),(750,0),(790,42),(820,42),(900,0),(1500,0)]:
            sample = dict(event="sample", pid=42, threads={"Ready":1}, age_ms=age)
            if code is not None:
                sample["status_code"] = code
            rows.append(sample)
        rows.append(dict(event="exit", pid=42, age_ms=500, code=0))
        result, = observer["summarize"](log, map(json.dumps,rows))
        self.assertEqual(result["exit_before_stop_ms"],290)
        self.assertEqual(result["unsignalled_status"], {"259":2,"0":3,"42":2})
        self.assertEqual(result["unqueried"],1)
        self.assertEqual(result["after_exit_time"]["samples"],7)
        before = result["after_exit_before_stop"]
        self.assertEqual(before["unsignalled_status"], {"259":1,"0":1})
        self.assertEqual(before["unqueried"],1)
        self.assertEqual(result["after_exit_after_kill"]["unsignalled_status"], {"0":2})
        self.assertEqual(result["after_kill"]["samples"],0)
        self.assertEqual(result["after_receipt"]["samples"],1)

    def test_wait_split_intersects_exit_uncertainty_with_actual_wait(self):
        for handoff in ("stop_ms=750 kill_return_ms=790",
                        "published_ms=790 published_code=0 deferred=true"):
            line = ("2026-01-01T12:00:03Z pdf_renderer: PDF browser exited prepare_ms=0 spawn_ms=20 "
                    f"browser_pid=51 receipt_ms=100 {handoff} wait_start_ms=800 exit_ms=3000")
            missed, = observer["summarize"]([line], [])
            self.assertNotIn("blocking_wait_split_ms", missed)
            for age, expected in [(400, (0, 0, 2200)), (795, (0, 15, 2185)),
                                  (1600, (800, 20, 1380)), (2995, (2195, 5, 0)),
                                  (3002, (2200, 0, 0))]:
                rows = [dict(event="start", pid=51, utc="2026-01-01T12:00:00Z"),
                        dict(event="exit", pid=51, age_ms=age, code=0)]
                result, = observer["summarize"]([line], map(json.dumps, rows))
                split = result["blocking_wait_split_ms"]
                self.assertEqual(split, dict(zip(
                    ("before_exit_time", "uncertain", "after_exit_time"), expected)))
                self.assertEqual(sum(split.values()), result["blocking_wait_ms"])

    def test_published_exit_is_distinct_from_cleanup(self):
        line = ("2026-01-01T12:00:03Z pdf_renderer: PDF browser exited prepare_ms=0 spawn_ms=10 "
                "browser_pid=51 receipt_ms=100 published_ms=800 published_code=0 exit_ms=3000 deferred=true")
        rows = [dict(event="start", pid=51, utc="2026-01-01T12:00:00Z")]
        for age in [400, 789, 791, 800, 801, 1800, 2200]:
            rows.append(dict(event="sample", pid=51, age_ms=age, threads={"Ready":1}))
        rows.append(dict(event="exit", pid=51, age_ms=2000, code=0))
        result, = observer["summarize"]([line], map(json.dumps, rows))
        self.assertEqual(result["after_receipt_ms"], 700)
        self.assertEqual(result["reap_ms"], 2200)
        self.assertEqual(result["after_receipt"]["samples"], 2)
        self.assertEqual(result["after_publication"]["samples"], 3)
        for before, after in [("code=0","code=259"), ("code=0","code=1"), ("receipt_ms=100",""),
                              ("800 ","3100 "), ("true","false")]:
            with self.assertRaises(ValueError):
                list(observer["summarize"]([line.replace(before, after)], map(json.dumps, rows)))

    def test_print_test_identity_matches_one_watcher(self):
        start = json.dumps(dict(event="start", pid=21))
        header = json.dumps(dict(event="watch", server=12, utc="2026-01-01T12:00:00Z"))
        def read(*lines):
            return observer["read_samples"](iter(lines), 12)[0]
        self.assertEqual(read(header, start)[21], [[json.loads(start)]])
        for invalid in [(), (start,), (header,header), (json.dumps(dict(event="watch",server=13)),start)]:
            with self.assertRaises(ValueError):
                read(*invalid)

    def test_unobserved_exit_before_watch_keeps_match_and_exact_clock_gap(self):
        log = ["2026-01-01T12:00:03.123456Z pdf_renderer: PDF browser exited "
               "prepare_ms=0 spawn_ms=10 browser_pid=42 receipt_ms=400 exit_ms=500"]
        def join(utc, *extra):
            header = dict(event="watch", server=12, utc=utc)
            row, = observer["summarize"](log, map(json.dumps, [header, *extra]), 12)
            return row

        late = "2026-01-01T13:00:03.533198+01:00"
        row = join(late)
        self.assertEqual(row["match"], "unobserved")
        self.assertEqual(row["watch_after_report_us"], 409742)
        for t in ["2026-01-01T12:00:03.123456Z", "2026-01-01T12:00:02Z"]:
            self.assertNotIn("watch_after_report_us", join(t))
        reused = join(late, dict(event="start", pid=42, utc="2026-01-01T12:00:05Z"))
        self.assertEqual(reused["match"], "clock-mismatch")
        self.assertNotIn("watch_after_report_us", reused)
        with self.assertRaises(ValueError):
            join("2026-01-01T12:00:03")

    def test_exit_status_and_wait_are_separate_even_without_process_samples(self):
        base = ('2026-01-01T12:00:03Z pagination{fixture="folio-regional-edited"}: '
                'pdf_renderer: PDF browser exited prepare_ms=0 spawn_ms=10 browser_pid=51 '
                'receipt_ms=100 still_active=3 query_errors=1 longest_query_ms=30 '
                'first_status_ms=250 wait_start_ms=810 exit_ms=3000 ')
        published = base + 'published_ms=800 published_code=0 deferred=true'
        result, = observer["summarize"]([published], [])
        self.assertEqual(result["match"], "unobserved")
        self.assertEqual(result["fixture"], "folio-regional-edited")
        self.assertEqual(result["status_after_receipt_ms"], 150)
        self.assertEqual(result["decision_after_status_ms"], 550)
        self.assertEqual(result["before_wait_ms"], 10)
        self.assertEqual(result["blocking_wait_ms"], 2190)
        self.assertEqual(result["still_active"], 3)
        stopped = (base.replace("exited", "stopped").replace("first_status_ms=250 ", "")
                   + 'stop_ms=700 kill_return_ms=730 pending=true deferred=false')
        result, = observer["summarize"]([stopped], [])
        self.assertTrue(result["inline_pending"])
        self.assertEqual(result["before_wait_ms"], 80)
        self.assertEqual(result["before_wait_ms"] + result["blocking_wait_ms"], result["reap_ms"])
        for invalid in [published.replace("=250", "=99"), published.replace("=250", "=801"),
                        published.replace("=810", "=799"), stopped.replace("=810", "=3001"),
                        stopped.replace("pending=true deferred=false", "pending=false deferred=true")]:
            with self.assertRaises(ValueError):
                list(observer["summarize"]([invalid], []))

    def test_pid_reuse_and_uncertain_intervals(self):
        log = ["2026-01-01T12:00:03Z pdf_renderer: PDF browser stopped prepare_ms=0 spawn_ms=10 "
               "browser_pid=42 receipt_ms=400 stop_ms=800 kill_return_ms=820 exit_ms=3000"]
        start = dict(event="start", pid=42, utc="2026-01-01T12:00:00Z")
        end = dict(event="exit", pid=42, age_ms=2000, code=1)
        rows = [dict(start, utc="2026-01-01T11:59:00Z"), end, start]
        for age in (400,500,790,820,900,1100,2200,2990):
            rows.append(dict(event="sample", pid=42, threads={"Ready":1}, age_ms=age))
        rows.append(end)

        def join():
            result, = observer["summarize"](log, map(json.dumps, rows))
            return result

        result = join()
        self.assertEqual(result["match"], "observed")
        self.assertEqual(result["reap_ms"], 2180)
        self.assertEqual(result["after_receipt"]["usable"], 1)
        self.assertNotIn("span_ms", result["after_receipt"])
        self.assertEqual(result["after_kill"]["span_ms"], 200)
        self.assertEqual(result["after_kill"]["thread_states"], {"ready_only":2})
        self.assertEqual(result["after_exit_time"]["usable"], 1)
        rows.append(start)
        self.assertEqual(join()["match"], "ambiguous")


if __name__ == "__main__":
    unittest.main()
