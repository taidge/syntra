"""Replay damaged copies of real first attempts after verifying the originals."""
from base64 import b64decode, b64encode
import json
import os
from pathlib import Path
from subprocess import run
import sys
from tempfile import TemporaryDirectory


def specs(suite):
    for child in suite.get("suites", []):
        yield from specs(child)
    yield from suite.get("specs", [])


def check(script, *args, error=None):
    result = run(["node", Path(__file__).with_name(script), *args], capture_output=True, text=True)
    if error is None:
        result.check_returncode()
    elif not result.returncode or error not in result.stderr:
        raise AssertionError(f"Expected {error}, got {result.stderr[:500]}")


def replay(report, spec, folder):
    # Keep the original annotations and attachment together, even for a
    # renamed control. A consistent record can still describe the wrong case.
    sample = {**report, "suites": [], "specs": [spec]}
    test = spec["tests"][0]
    attachment = next(a for a in test["results"][0]["attachments"] if a["name"] == "calc-startup")
    original = b64decode(attachment["body"])
    path = folder/"control.json"

    def inspect(error=None):
        path.write_text(json.dumps(sample), encoding="utf8")
        check("inspect-calc-startup.mjs", path, error=error)

    inspect()
    if report["config"]["metadata"]["traceCompilers"] and "workerProbe" in json.loads(original):
        data = json.loads(original)
        events = data["compilerEvents"]
        pos = events.index("worker:start")
        refusal = data["workerProbe"]["result"] == "refused"
        for damaged, error in (
            (events[:pos] + events[pos + 1:], "Wrong native compiler call"),
            (events + ["worker:ion"], "Unexpected compiler events"),
            (events[:pos + 1] + ["worker:start"] + events[pos + 1:],
             "Unexpected compiler events" if refusal else "Missing or invalid available tiers for worker"),
        ):
            data["compilerEvents"] = damaged
            attachment["body"] = b64encode(json.dumps(data).encode()).decode()
            inspect(error)
    if "after two page refusals" in spec["title"] or "page-only compiler refusal" in spec["title"]:
        if report["config"]["metadata"]["traceCompilers"] and "after two page refusals" in spec["title"]:
            data = json.loads(original)
            data["compilerEvents"] = ["later:start", "later:baseline"]
            attachment["body"] = b64encode(json.dumps(data).encode()).decode()
            inspect("Wrong native compiler call")
        for change, error in (
            ("missing", "Missing compiler probe after worker"),
            ("reversed", "Page probe precedes worker reply"),
            ("swapped", "Wrong startup outcome"),
            ("unneeded", "Unexpected compiler probe after worker"),
        ):
            data = json.loads(original)
            worker = data["workerProbe"]
            if change == "missing":
                del worker["pageAfter"]
            elif change == "reversed":
                worker["pageAfter"]["ms"] = worker["ms"] - 1
            elif change == "unneeded":
                data["compilerProbe"] = "compiled"
            else:
                worker["pageAfter"]["result"] = ("compiled" if "page-only" in spec["title"]
                                                   else data["compilerProbe"])
            attachment["body"] = b64encode(json.dumps(data).encode()).decode()
            inspect(error)
        return

    if report["config"]["metadata"]["traceCompilers"]:
        if "both Firefox compilers disabled" in spec["title"]:
            damaged = [
                (["immediate:start", "loader:start", "later:start"], "Wrong native compiler call"),
                (["loader:start", "immediate:start", "later:start", "later:ion", "worker:start"], "Wrong native compiler call"),
            ]
        elif "during application launch" in spec["title"]:
            damaged = [(["loader:start", "loader:baseline"], "Unexpected compiler events")]
        else:
            damaged = [
                (None, "Missing compiler events"),
                (["later:start"], "Missing or invalid available tiers"),
                (["later:start", "immediate:baseline"], "Missing or invalid available tiers"),
            ]
        for events, error in damaged:
            data = json.loads(original)
            data["compilerEvents"] = events
            attachment["body"] = b64encode(json.dumps(data).encode()).decode()
            inspect(error)
    if "during application launch" in spec["title"]:
        data = json.loads(original)
        data["navigationType"] = "navigate"
        attachment["body"] = b64encode(json.dumps(data).encode()).decode()
        inspect("Wrong startup navigation type")
        return
    for worker, error in (
        (None, "Missing or invalid worker probe"),
        ({"result":"compiled","ms":-1}, "Worker probe timestamp out of order"),
        ({"result":"no-budget"}, "Wrong worker probe outcome"),
    ):
        data = json.loads(original)
        data["workerProbe"] = worker
        attachment["body"] = b64encode(json.dumps(data).encode()).decode()
        inspect(error)
    if "both Firefox compilers disabled" in spec["title"]:
        # An ordinary incident must never claim two native refusals if the
        # separate global returned no evidence of compiler availability.
        for result in ("timeout", "no-budget", "unavailable", "other-error", "worker-error"):
            data = json.loads(original)
            worker = data["workerProbe"]
            worker["result"] = result
            if result in ("no-budget", "unavailable"):
                del worker["ms"]
            attachment["body"] = b64encode(json.dumps(data).encode()).decode()
            incident = {**sample, "specs": [{**spec, "title": "Unclassified startup failure"}]}
            path.write_text(json.dumps(incident), encoding="utf8")
            actual = run(["node", Path(__file__).with_name("inspect-calc-startup.mjs"), path],
                         capture_output=True, text=True)
            assert actual.returncode == 1, (actual.returncode, actual.stderr)
            evidence = json.loads(actual.stdout)
            record, = evidence["records"]
            assert evidence["incidents"] == 1 and record["compiler"]["outcome"] == "worker-inconclusive"
        for key, value, error in (
            ("trace", False, "Unexpected Firefox profile or overrides"),
            ("build", "0.0_1/1", "Firefox profile version mismatch"),
            ("baseline", None, "Unexpected Firefox profile or overrides"),
            ("optimizing", True, "Unexpected Firefox profile or overrides"),
            ("path", "unexpected", "Unexpected Firefox profile or overrides"),
            ("missing", None, "Missing Firefox profile"),
        ):
            data = json.loads(original)
            if key == "missing":
                del data["firefoxProfile"]
            else:
                data["firefoxProfile"][key] = value
            attachment["body"] = b64encode(json.dumps(data).encode()).decode()
            inspect(error)
        return

    for case in ("immediate", "later", "missing", "reversed", "swapped"):
        data = json.loads(original)
        mark = next(s for s in data["stages"] if s["name"] == "compiler probe")
        if case == "immediate":
            mark["result"] = "compiled"
        elif case == "later":
            data["compilerProbe"] = mark["result"]
        elif case == "missing":
            del data["compilerProbeMs"]
        elif case == "reversed":
            data["compilerProbeMs"] = mark["ms"] - 1
        else:
            spec["title"] = "Calc identifies WASM startup failure during WASM request @ui"
        attachment["body"] = b64encode(json.dumps(data).encode()).decode()
        if case in ("missing", "reversed"):
            inspect("Compiler probe timestamps out of order")
        elif case == "later":
            inspect("Missing compiler probe after worker")
        else:
            inspect("Wrong startup phase" if case == "swapped" else "Wrong startup outcome")


def partners(report, name):
    spec, = specs(report)
    pair = []
    for test in spec["tests"]:
        attachment, = (a for a in test["results"][0]["attachments"] if a["name"] == name)
        row = json.loads(b64decode(attachment["body"]))
        if row["round"] == 0:
            pair.append((row, attachment))
    assert len(pair) == 2
    return pair


def replay_timings(timings, folder):
    for name in ("save-workers-1", "save-workers-2", "filter-workers-1", "filter-workers-2", "comparison"):
        path = timings/(name+".json")
        (folder/path.name).write_bytes(path.read_bytes())
        if name != "comparison":
            host = path.with_suffix(".host.json")
            (folder/host.name).write_bytes(host.read_bytes())

    damaged = 0
    def verify(error=None):
        nonlocal damaged
        check("compare-calc-ui.mjs", folder, "3", "--verify", error=error)
        if error:
            damaged += 1

    verify()
    host_path = folder/"save-workers-1.host.json"
    raw_host = host_path.read_bytes()
    following = json.loads((folder/"save-workers-2.json").read_bytes())
    next_start = following["config"]["metadata"]["calcHost"]["samples"][0]["at"]
    for fault, error in [
        ("mix", "Missing or mixed Calc exit sample"),
        ("early", "Calc host sample precedes Playwright completion"),
        ("late", "Calc host sample overlaps a previous run"),
        ("missing", "Invalid compiler snapshot"),
        ("decrease", "Invalid Calc host deltas"),
        ("cores", "Invalid Calc host interval"),
        ("between", "Invalid Calc host deltas"),
        ("tamper", "Timing evidence mismatch"),
    ]:
        host = json.loads(raw_host)
        if fault == "mix":
            host["instance"] = following["config"]["metadata"]["instance"]
        elif fault == "early":
            host["sample"]["at"] = 1
        elif fault == "late":
            host["sample"]["at"] = next_start + 1
        elif fault == "missing":
            del host["compilers"]
        elif fault == "decrease":
            host["sample"]["busy"] = 0
        elif fault == "cores":
            host["sample"]["logical"] += 1
        elif fault == "between":
            host["sample"]["busy"] = following["config"]["metadata"]["calcHost"]["samples"][0]["busy"] + 1
        else:
            host["sample"]["free"] += 1
        host_path.write_text(json.dumps(host), encoding="utf8")
        verify(error)
    host_path.write_bytes(raw_host)
    path = folder/"filter-workers-1.json"
    original = path.read_bytes()
    for fault, error in [
        ("serial", "Invalid benchmark round"),
        ("repeat", "Wrong benchmark project configuration"),
        ("worker", "Invalid or reused benchmark worker"),
        ("duration", "Interval exceeds test duration"),
        ("clock", "Sample outside the run"),
        ("project", "Wrong benchmark project identity"),
        ("start", "Test outside the run"),
        ("outcome", "Unexpected benchmark outcome"),
        ("errors", "Benchmark errors"),
        ("host", "Calc host sample overlaps a previous run"),
    ]:
        report = json.loads(original)
        spec, = specs(report)
        first, second = spec["tests"][:2]
        result = first["results"][0]
        attachment, = (a for a in result["attachments"] if a["name"]=="calc-filter-timing")
        row = json.loads(b64decode(attachment["body"]))
        if fault == "serial":
            row["round"] = 0
        elif fault == "repeat":
            project, = (p for p in report["config"]["projects"] if p["name"]==first["projectName"])
            project["repeatEach"] += 1
        elif fault == "worker":
            result["workerIndex"] = second["results"][0]["workerIndex"]
        elif fault == "duration":
            # Widen the UTC envelope enough to hide the missing time if
            # the verifier incorrectly uses the inner interval as elapsed.
            result["duration"] = int(row["actions"]["redoMs"][1]-row["actions"]["clearMs"][0])-5
            row["utcSamples"][0]["utcStart"] -= 10
        elif fault == "clock":
            # The latest possible first action still fits. The earliest
            # lies before Playwright started the test.
            from datetime import datetime, timezone
            start = row["actions"]["clearMs"][0]
            anchor = row["utcSamples"][0]
            latest = anchor["utcUs"]/1000 + start - anchor["utcStart"]
            anchor["utcStart"] -= 10
            anchor["utcUs"] -= 10_000
            result["startTime"] = datetime.fromtimestamp((latest-4)/1000,timezone.utc).isoformat()
        elif fault == "project":
            first["projectId"] = "another-project"
        elif fault == "start":
            result["startTime"] = "2000-01-01T00:00:00Z"
        elif fault == "outcome":
            first["expectedStatus"] = "failed"
        elif fault == "errors":
            result["errors"].append({"message":"teardown failed"})
        else:
            previous = json.loads((folder/"save-workers-2.json").read_bytes())
            report["config"]["metadata"]["calcHost"]["samples"] = previous["config"]["metadata"]["calcHost"]["samples"]
        attachment["body"] = b64encode(json.dumps(row).encode()).decode()
        path.write_text(json.dumps(report),encoding="utf8")
        verify(error)
    path.write_bytes(original)
    path = folder/"save-workers-2.json"
    original = path.read_bytes()
    for key, value, error in (
        ("instance", "wrong", "Missing or mixed Calc host samples"),
        ("before", {"1@123": -1}, "Invalid compiler snapshot"),
        ("samples", [], "Missing or mixed Calc host samples"),
    ):
        report = json.loads(original)
        report["config"]["metadata"]["calcHost"][key] = value
        path.write_text(json.dumps(report), encoding="utf8")
        verify(error)
    report = json.loads(original)
    host = report["config"]["metadata"]["calcHost"]
    host["samples"].reverse()
    path.write_text(json.dumps(report), encoding="utf8")
    verify("Invalid Calc host interval")
    host["samples"].reverse()
    host["before"], host["after"] = {"17@6200": 2}, {"17@6200": 1}
    path.write_text(json.dumps(report), encoding="utf8")
    verify("Compiler CPU counter decreased")
    path.write_bytes(original)
    report = json.loads(original)
    for key, value, error in (
        ("request_id", "unrelated", "Wrong PUT trace"),
        ("transaction_finished", "false", "Expected a finished document transaction"),
        ("reserve_wait_us", None, "Invalid PUT writer queue attribution"),
        ("finish_wait_us", -1, "Invalid PUT writer queue attribution"),
        ("commit_wait_us", 10**12, "Invalid PUT writer queue attribution"),
        ("local_finish_us", "short", "Invalid PUT writer queue attribution"),
        ("local_writes", 2, "Expected one local PUT write"),
        ("local_queue_us", -1, "Invalid local PUT timing"),
        ("local_resume_us", None, "Invalid local PUT timing"),
        ("local_write_us", 10**12, "Invalid local PUT timing"),
        ("local_finish_us", "overlap", "Invalid local PUT timing"),
        ("writer_wait_us", 10**12, "Invalid PUT stage duration"),
        ("transaction_begin_wait_us", 10**12, "Invalid PUT stage duration"),
        ("elapsed_us", 10**12, "PUT trace exceeds browser interval"),
    ):
        sample = json.loads(original)
        spec, = specs(sample)
        files = spec["tests"][0]["results"][0]["attachments"]
        trace, = (a for a in files if a["name"] == "calc-save-trace")
        data = json.loads(b64decode(trace["body"]))
        if value == "short":
            # Keep the individual writer wait within the request total.
            data.update(local_finish_us=0, finish_wait_us=1, reserve_wait_us=0, commit_wait_us=0)
            data["writer_wait_us"] = max(data["writer_wait_us"], 1)
        elif value == "overlap":
            # Each interval fits by itself, but the sum cannot fit in the parent.
            assert data["document_write_us"] > 0
            data["local_reserve_us"] = data[key] = data["document_write_us"]
        else:
            data[key] = value
        trace["body"] = b64encode(json.dumps(data).encode()).decode()
        path.write_text(json.dumps(sample), encoding="utf8")
        verify(error)

    windows = report["config"]["metadata"]["benchmark"]["os"].startswith("win32 ")
    counter, wrong = ("cycles", "cpuUs") if windows else ("cpuUs", "cycles")
    thread_controls = [
        ("Invalid PUT thread counter", lambda r: r["driver"]["sent"].pop(counter)),
        ("Invalid PUT thread counter", lambda r: r["driver"]["received"].update({wrong: 0})),
        ("Reversed PUT thread counter", lambda r: r["driver"]["sent"].update({counter: 2**52})),
    ]
    if windows:
        def impossible_reasons(row):
            for sample in ("sent", "continued", "received"):
                row["driver"][sample].update(switches=10, waitMask="0000000000000001")

        thread_controls.append(("Inconsistent PUT driver thread",
                                lambda r: r["driver"]["continued"].update(tid=0)))

        thread_controls.extend([
            ("Invalid PUT UTC sample", lambda r: r["driver"]["sent"].pop("utcUs")),
            ("Invalid PUT UTC sample", lambda r: r["driver"]["received"].update(utcUs=0)),
            ("Invalid PUT UTC sample", lambda r: r["driver"]["continued"].update(utcStart=-1)),
            ("Invalid PUT UTC sample", lambda r: r["driver"]["sent"].update(utcEnd=10**9)),
            ("Reversed PUT UTC samples", lambda r: r["driver"]["received"].update(
                utcUs=r["driver"]["sent"]["utcUs"] - 1)),
            ("Invalid PUT context switch count", lambda r: r["driver"]["sent"].pop("switches")),
            ("Invalid PUT context switch count", lambda r: r["driver"]["received"].update(switches=2**32)),
            ("Reversed PUT context switch count", lambda r: r["driver"]["sent"].update(switches=2**32-1)),
            ("Invalid PUT wait reason mask", lambda r: r["driver"]["continued"].pop("waitMask")),
            ("Invalid PUT wait reason mask", lambda r: r["driver"]["received"].update(waitMask="1"+"0"*16)),
            ("Too many PUT wait reasons", impossible_reasons),
        ])
    else:
        thread_controls.append(("Invalid PUT context switch count",
                                lambda r: r["driver"]["received"].update(switches=1)))

        thread_controls.append(("Invalid PUT wait reason mask",
                                lambda r: r["driver"]["continued"].update(waitMask="0"*16)))

    def double_count_ack(row):
        worker = row["driver"]
        start, end = worker["sent"]["end"], worker["received"]["at"]
        span = end - start
        # Each adjacent delta fits its own bracket, but together they
        # require more idle time than the complete route-to-headers window.
        worker["sent"].update(at=start, idle=0)
        worker["continued"] = dict(worker["sent"], at=start+span/4, end=end-span/4, idle=span*0.7)
        worker["received"].update(end=end, idle=span*1.4)

    for error, mutate in (
        *thread_controls,
        ("Missing PUT driver process", lambda r: r["driver"].pop("pid")),
        ("Invalid PUT driver sample", lambda r: r["driver"]["sent"].update(idle=-1)),
        ("Invalid PUT route timing", lambda r: r["driver"]["sent"].update(end=10**9)),
        ("Inconsistent PUT driver poll time", lambda r: r["driver"]["received"].update(idle=10**9)),
        ("Invalid PUT route timing", lambda r: r["driver"]["received"].update(end=10**9)),
        ("Inconsistent PUT driver poll time", double_count_ack),
        ("Invalid PUT network timestamps", lambda r: r["network"].update(requestStart=-1)),
        ("PUT network interval outside save", lambda r: r["network"].update(responseStart=10**9)),
        ("PUT resource timing mismatch", lambda r: r["resource"].update(responseStart=10**9)),
        ("Missing PUT clock samples", lambda r: r["clocks"].pop()),
        ("Unordered PUT clock samples", lambda r: r["clocks"].reverse()),
        ("PUT clock bounds do not intersect", lambda r: r["clocks"][-1].__setitem__(1, 10**9)),
    ):
        sample = json.loads(original)
        row, attachment = partners(sample, "calc-ui-timing")[0]
        mutate(row)
        attachment["body"] = b64encode(json.dumps(row).encode()).decode()
        path.write_text(json.dumps(sample), encoding="utf8")
        verify(error)

    duplicate = json.loads(original)
    (first, _), (second, attachment) = partners(duplicate, "calc-ui-timing")
    second["driver"]["pid"] = first["driver"]["pid"]
    attachment["body"] = b64encode(json.dumps(second).encode()).decode()
    path.write_text(json.dumps(duplicate), encoding="utf8")
    verify("Shared PUT driver across parallel browsers")

    report["config"]["metadata"]["traceCompilers"] = True
    path.write_text(json.dumps(report), encoding="utf8")
    verify("Compiler tracing distorts interaction timings")
    report = json.loads(original)
    spec, = specs(report)
    # Keep both sample intervals intact and relabel both the project and its timing.
    for test in spec["tests"]:
        if test["projectName"] == "firefox-smoke":
            attachment, = (a for a in test["results"][0]["attachments"] if a["name"] == "calc-ui-timing")
            row = json.loads(b64decode(attachment["body"]))
            if row["round"] == 0:
                test["projectId"] = test["projectName"] = row["project"] = "ui-tests"
                attachment["body"] = b64encode(json.dumps(row).encode()).decode()
                break
    path.write_text(json.dumps(report), encoding="utf8")
    verify("Same browser on both workers")
    path.write_bytes(original)

    report = json.loads(original)
    spec, = specs(report)
    for test in spec["tests"]:
        attachment, = (a for a in test["results"][0]["attachments"] if a["name"]=="calc-ui-timing")
        row = json.loads(b64decode(attachment["body"]))
        # Relabel both partners together, leaving all intersections intact.
        row["round"] = 2-row["round"]
        attachment["body"] = b64encode(json.dumps(row).encode()).decode()
    path.write_text(json.dumps(report),encoding="utf8")
    verify("Out-of-order benchmark round")
    path.write_bytes(original)

    for scenario, name, metrics in [
        ("save", "calc-ui-timing", ("loadMs", "switchMs", "saveMs")),
        ("filter", "calc-filter-timing", ("clearMs", "undoMs", "redoMs"))
    ]:
        path = folder/(scenario+"-workers-2.json")
        original = path.read_bytes()
        for metric in metrics:
            report = json.loads(original)
            pair = partners(report, name)
            start = max(r["timeOrigin"] + r["actions"][metric][0] for r, _ in pair)
            end = min(r["timeOrigin"] + r["actions"][metric][1] for r, _ in pair)
            for i, (row, attachment) in enumerate(pair):
                # Keep all other action intervals intact.
                row["actions"][metric][1 - i] = start - row["timeOrigin"] + (end - start) * (i + 1) / 3
                attachment["body"] = b64encode(json.dumps(row).encode()).decode()
            path.write_text(json.dumps(report), encoding="utf8")
            verify(metric+" did not overlap in round 0")
        path.write_bytes(original)

    path = folder/"filter-workers-2.json"
    original = path.read_bytes()
    report = json.loads(original)
    spec, = specs(report)
    spec["title"] = "Another filter test"
    path.write_text(json.dumps(report), encoding="utf8")
    verify("Wrong benchmark case")

    for fault, error in [
        ("missing", "Missing or out-of-order actions"),
        ("reversed", "Overlapping or reversed actions"),
        ("no_utc", "Invalid Calc UTC anchors"),
        ("in_action", "Invalid Calc UTC anchors"),
        ("backward_clock", "Invalid Calc UTC anchors"),
        ("uncertain", "clearMs did not overlap in round 0"),
        ("gap", "clearMs did not overlap in round 0"),
    ]:
        report = json.loads(original)
        pair = partners(report, "calc-filter-timing")
        start = max(r["timeOrigin"]+r["actions"]["clearMs"][0] for r,_ in pair)
        end = min(r["timeOrigin"]+r["actions"]["redoMs"][1] for r,_ in pair)
        if fault == "uncertain":
            end = min(r["timeOrigin"]+r["actions"]["clearMs"][1] for r,_ in pair)
        for i,(row, attachment) in enumerate(pair):
            actions = row["actions"]
            if fault == "missing":
                del actions["undoMs"]
            elif fault == "reversed":
                actions["clearMs"].reverse()
            elif fault == "no_utc":
                del row["utcSamples"]
            elif fault == "in_action":
                row["utcSamples"][0]["utcEnd"] = actions["clearMs"][1]
            elif fault == "backward_clock":
                row["utcSamples"][1]["utcUs"] = row["utcSamples"][0]["utcUs"] - 1000
            elif fault == "uncertain":
                # Identical nominal action windows, but a descheduled
                # clock read leaves no guaranteed concurrent interval.
                at = (start + end)/2 - row["timeOrigin"]
                width = min(3, (end - start)/4)
                actions["clearMs"] = [at, at + width]
                row["utcSamples"][0]["utcStart"] -= width + 5
            else:
                # Nest one worker's entire measurement in the other
                # worker's gap. Only the enclosing intervals intersect.
                for name, step in zip(actions, ([0, 7, 8], [2, 3, 4])[i], strict=True):
                    actions[name] = [(start-row["timeOrigin"]) + (end-start)*n/10
                                     for n in (step, step+1)]
            attachment["body"] = b64encode(json.dumps(row).encode()).decode()
        path.write_text(json.dumps(report), encoding="utf8")
        verify(error)

    path.write_bytes(original)
    summary = folder/"comparison.json"
    original = summary.read_bytes()
    for table, field in (("actionOverlaps","durationMs"),("rounds","sharedMs")):
        data = json.loads(original)
        data[table][0][field] += 1
        summary.write_text(json.dumps(data), encoding="utf8")
        verify("Timing evidence mismatch")
    check_poll_bounds(folder, counter)
    return damaged


def check_poll_bounds(folder, counter):
    # Keep both actual network intervals. Make one driver poll throughout
    # the save and the other only after headers, with a late route ACK.
    path = folder/"save-workers-2.json"
    report = json.loads(path.read_bytes())
    polling = {}
    pair = partners(report,"calc-ui-timing")
    # Separate only the downloads. They need no barrier, and their zero
    # intersection must still be visible among the twenty-one measurements.
    def midpoint(item):
        row = item[0]
        anchor = row["utcSamples"][0]
        return anchor["utcUs"]/1000 - anchor["utcStart"] + sum(row["actions"]["downloadMs"])/2
    pair.sort(key=midpoint)
    for index, (row, attachment) in enumerate(pair):
        download = row["actions"]["downloadMs"]
        download[1-index] = download[index] + (download[1-index]-download[index])/4
        worker = row["driver"]
        start, end = worker["sent"]["end"], worker["received"]["at"]
        late = (end + row["actions"]["downloadMs"][1])/2
        def point(at, idle, ticks):
            sample = dict(worker["sent"], at=at, end=at, idle=idle, **{counter: ticks})
            if counter == "cycles":
                sample.update(utcStart=at, utcEnd=at, utcUs=int((row["timeOrigin"] + at) * 1000))
                sample["switches"] = ticks // 10
                # The pre-route bit must be ignored, as must a late ACK.
                mask = {100: 1, 110: 1 << 32, 120: 1 << 63, 150: 1 << 30}[ticks]
                sample["waitMask"] = f"{mask:016x}"
            return sample
        worker.update(sent=point(start, 0, 100), received=point(end, 0 if index else end-start, 120),
                      continued=point(late, late-end, 150) if index else point((start+end)/2, (end-start)/2, 110))
        polling[row["requestId"]] = not index
        attachment["body"] = b64encode(json.dumps(row).encode()).decode()
    path.write_text(json.dumps(report), encoding="utf8")
    run(["node",Path(__file__).with_name("compare-calc-ui.mjs"),folder,"3"], check=True,
        capture_output=True, env={**os.environ,"GITHUB_STEP_SUMMARY":""})
    summary = json.loads((folder/"comparison.json").read_bytes())
    rounds = {(r["round"], r["metric"]):r["sharedMs"] for r in summary["rounds"]}
    assert len(rounds)==21 and rounds[0,"downloadMs"]==0
    for row in summary["scenarios"]["save"]["parallel"]:
        if row["requestId"] not in polling:
            continue
        active = polling.pop(row["requestId"])
        waits = ([{"from":"route","to":"ack","reasons":["WrPreempted"]},
                  {"from":"ack","to":"headers","reasons":[63]}] if active else
                 [{"from":"route","to":"headers","reasons":[63]}])
        switches = dict(toHeaders=2, toAck=1 if active else None, waits=waits) if counter == "cycles" else None
        assert row["delivery"]["thread"] == dict(unit=counter, toHeaders=20, toAck=10 if active else None,
                                                  switches=switches)
        delivery = row["delivery"]
        worker = row["driver"]
        elapsed = worker["received"]["at"]-worker["sent"]["end"]
        outside = elapsed-delivery["requestMs"]
        assert abs(delivery["pollMs"] - (elapsed if active else 0)) < 1e-6
        for key, expected in (("dispatchPollMs",delivery["dispatchMs"]),
                              ("notificationPollMs",delivery["notificationMs"]),
                              ("outsideRequestPollMs",[outside,outside])):
            bounds = expected if active else [0,0]
            assert all(abs(a-b)<1e-6 for a,b in zip(delivery[key],bounds,strict=True)), (key,delivery)
    assert not polling


def main(timings, *reports):
    with TemporaryDirectory(dir=timings.parent) as tmp:
        folder = Path(tmp)
        raw = "save-workers-1.json"
        first = json.loads((timings/raw).read_bytes())
        first["config"]["metadata"]["benchmark"]["calcSources"]["tests/calc.ui.spec.ts"] = "0"*64
        (folder/raw).write_text(json.dumps(first), encoding="utf8")
        check("compare-calc-ui.mjs", folder, "3", "--verify", error="Calc test sources differ")
        damaged = replay_timings(timings, folder)
        profiles = False
        controls = {title: set() for title in ("transient compiler refusal", "during application launch",
                                             "after two page refusals", "page-only compiler refusal")}
        for path in reports:
            report = json.loads(path.read_bytes())
            for spec in specs(report):
                if "both Firefox compilers disabled" in spec["title"]:
                    replay(report, spec, folder)
                    profiles |= report["config"]["metadata"]["traceCompilers"]
                for title, projects in controls.items():
                    if title in spec["title"]:
                        for test in spec["tests"]:
                            replay(report, {**spec, "tests": [test]}, folder)
                            projects.add(test["projectName"])
        for title, projects in controls.items():
            if projects != {"firefox-smoke", "ui-tests"}:
                raise AssertionError(f"Missing control {title} for one or both browsers, found {projects}")
        if not profiles:
            raise AssertionError("Missing Firefox compiler preference control")
        print(f"Verified both polling extremes. Rejected changed Calc sources, {damaged} damaged timing bundles, six Firefox profiles, damaged page and worker compiler traces, "
              "nine worker observations, five inconclusive incidents and fourteen startup records per browser")


if __name__ == "__main__":
    main(*map(Path, sys.argv[1:]))
