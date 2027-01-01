"""Run with the Python interpreter that supplies PyUNO."""
from pathlib import Path
from runpy import run_path
import json
import tempfile
import os
import subprocess
import sys
import time
import office_process
from unittest.mock import Mock, patch
from threading import Event

runner = run_path(str(Path(__file__).with_name("check-writer-revisions-lo.py")))
OfficeProfile = runner["OfficeProfile"]
shutdown = runner["shutdown"]
from com.sun.star.lang import DisposedException


def verify():
    cleanup = tempfile.TemporaryDirectory.cleanup
    attempts = []

    def locked_once(profile):
        attempts.append(profile.name)
        if len(attempts) == 1:
            raise PermissionError("profile still in use")
        return cleanup(profile)

    with patch.object(tempfile.TemporaryDirectory, "cleanup", locked_once):
        try:
            with OfficeProfile() as root:
                assert Path(root).is_dir()
                raise DisposedException("closed bridge", None)
        except DisposedException as exc:
            assert exc.Message == "closed bridge"
        else:
            raise AssertionError("profile cleanup swallowed the UNO error")
    assert attempts == [root, root] and not Path(root).exists()


def verify_test_settings():
    from xml.etree.ElementTree import parse

    oor = "{http://openoffice.org/2001/registry}"
    for locale in (None, "ka-GE", "lv-LV", "nn-NO"):
        with OfficeProfile() as directory:
            base = Path(directory)
            profile = office_process.create_profile(base, locale)
            assert profile == base/"profile"
            xml = profile/"user"/"registrymodifications.xcu"
            tree = parse(xml)
            props = {(item.get(oor+"path"), p.get(oor+"name")): p for item in tree.getroot() for p in item}
            job = "/org.openoffice.Office.Jobs/Jobs/org.openoffice.Office.Jobs:Job['UpdateCheck']/Arguments"
            assert props[job, "AutoCheckEnabled"].get(oor+"type") == "xs:boolean"
            expected = {(job, "AutoCheckEnabled"): "false", ("/org.openoffice.Office.Update/Update", "Enabled"): "false"}
            if locale:
                expected["/org.openoffice.Setup/L10N", "ooSetupSystemLocale"] = locale
            assert {key:p.findtext("value") for key,p in props.items()} == expected
            try:
                office_process.create_profile(base, "fr-FR")
            except FileExistsError:
                pass
            else:
                raise AssertionError("Reused a profile")


def verify_shutdown():
    for mode in ("normal", "veto", "disconnected", "unverified", "stuck"):
        process, desktop = Mock(), Mock()
        stopped = Event()
        process.poll.side_effect = lambda: 0 if stopped.is_set() else None
        process.wait.side_effect = lambda timeout, **_: stopped.set()
        desktop.terminate.return_value = mode == "normal"
        if mode == "disconnected":
            desktop.terminate.side_effect = DisposedException("closed bridge", None)
        if mode == "stuck":
            desktop.terminate.side_effect = lambda: stopped.wait(2)
        killed = []

        def stop():
            if process.poll() is None:
                killed.append(mode)
                stopped.set()

        stages = []
        try:
            shutdown(None if mode == "unverified" else desktop, process, stop,
                     grace=0.05 if mode == "stuck" else 5, record=lambda name, **_: stages.append(name))
        except TimeoutError as exc:
            assert mode == "stuck" and "shutdown request" in str(exc)
        except RuntimeError as exc:
            assert mode in ("veto", "disconnected", "unverified") and "not accepted" in str(exc)
        else:
            assert mode == "normal"
        assert stages[-2:] == ["accepted" if mode == "normal" else "forced", "reaped"]
        assert stopped.is_set() and killed == ([] if mode == "normal" else [mode])
        assert desktop.terminate.call_count == int(mode != "unverified")
        process.wait.assert_called_once()


def verify_first_failure():
    from office_observation import Observation

    for step in ("read", "discard", "close", "drain", "open"):
        report = {}
        load, toolkit = Mock(), Mock()
        doc = load.return_value
        for name, method in (("open", load), ("discard", doc.setModified), ("close", doc.close),
                             ("drain", toolkit.processEventsToIdle)):
            if step == name or step == "read" and name != "open":
                method.side_effect = DisposedException(name, None)

        check = Observation(load, toolkit, report, Mock())
        try:
            with check.open(Path(__file__), discard=True):
                if step == "read":
                    check.step("read", sheet="A", cell="B3")
                    check.expect("value", 2, 1)
        except (AssertionError, DisposedException) as error:
            assert report["failure"]["stage"] == step, report
            if step == "read":
                assert isinstance(error, AssertionError)
                assert [e["stage"] for e in report["cleanup_errors"]] == ["discard", "close", "drain"]
            else:
                assert isinstance(error, DisposedException) and error.Message == step
        else:
            raise AssertionError("Missing " + step)
        assert doc.close.call_count == toolkit.processEventsToIdle.call_count == int(step != "open")


def verify_writer_disposal():
    from writer_downloads import ObservedDocument
    doc = Mock()
    doc.close.side_effect = DisposedException("later close", None)
    original = DisposedException("first read", None)
    with tempfile.TemporaryDirectory() as folder:
        output = Path(folder)/"failure.json"
        try:
            with ObservedDocument(output, Path(__file__), lambda _: doc) as (_, step):
                step("text", paragraph=3)
                raise original
        except DisposedException as exc:
            assert exc is original
        else:
            raise AssertionError("Lost the original Writer exception")
        failure = json.loads(output.read_bytes())
        assert failure["position"]["location"] == dict(paragraph=3)
        assert "first read" in failure["error"] and "later close" in failure["cleanup_error"]
        doc.close.assert_called_once_with(True)


def verify_slow_exit():
    desktop, process, stop, record = Mock(), Mock(), Mock(), Mock()
    desktop.terminate.return_value = True
    process.poll.return_value = None
    process.wait.side_effect = subprocess.TimeoutExpired("test", 14)
    try:
        shutdown(desktop, process, stop, record=record)
    except subprocess.TimeoutExpired:
        assert [call.args[0] for call in record.call_args_list] == ["accepted", "shutdown timeout"]
        stop.assert_called_once()
    else:
        raise AssertionError("Lost timeout after accepted shutdown")


def verify_owned_processes():
    import _winapi as win
    python = Path(sys.executable)
    if python.is_dir():
        python = python.parent / "python.exe"
    command = [str(python), "-B", "-c", "import time;time.sleep(120)"]
    # Exercise the same wait and forced shutdown as the Office launcher.
    # Only the bridge reply is simulated. The process is genuinely alive.
    desktop = Mock()
    desktop.terminate.return_value = True
    hung = office_process.start(command)
    events = []
    started = time.monotonic()
    try:
        try:
            shutdown(desktop, hung, hung.stop, record=lambda stage, *_: events.append(stage))
        except subprocess.TimeoutExpired:
            assert events[0] == "accepted" and events[-1] == "shutdown timeout", events
            elapsed = time.monotonic() - started
            assert elapsed >= runner["SHUTDOWN_GRACE"] - 1
            hung.wait(timeout=15)
            assert not hung.members() and hung.poll() != 0
            print(f"Verified accepted shutdown with a stalled launcher after {elapsed:.3f}s")
        else:
            raise AssertionError("Stalled launcher escaped the shutdown deadline")
    finally:
        hung.close()

    # An abruptly stopped PDF conversion must release the entire profile
    # before TemporaryDirectory tries to unlink it, even if the parent exited.
    with tempfile.TemporaryDirectory() as profile:
        lock = Path(profile) / "extensions.pmap"
        child = [str(python), "-B", "-c",
                 "import sys,time;f=open(sys.argv[1],'wb');f.write(b'1');f.flush();time.sleep(120)", str(lock)]
        holder = office_process.start([str(python), "-B", "-c",
            "import sys,subprocess;subprocess.Popen(sys.argv[1:])", *child])
        try:
            deadline = time.monotonic()+30
            while (holder.poll() is None or not lock.exists() or not lock.stat().st_size) and time.monotonic()<deadline:
                time.sleep(.05)
            assert holder.poll()==0 and lock.stat().st_size==1
            try:
                lock.unlink()
            except PermissionError:
                pass
            else:
                raise AssertionError("Office worker did not hold the profile file")
        finally:
            holder.close()
        lock.unlink()
    print("Profile file released before close returned")

    other = office_process.start(command)
    handle = win.OpenProcess(win.SYNCHRONIZE, False, other.pid)
    try:
        process = office_process.start([str(python), "-B", "-c",
            "import sys,subprocess;subprocess.Popen(sys.argv[1:])", *command])
        try:
            deadline = time.monotonic()+30
            while process.poll() is None and time.monotonic() < deadline:
                time.sleep(.05)
            state = process.snapshot()
            assert state["status"] == 0 and state["members"] and state["children"], state
            try:
                process.wait(timeout=.05)
            except subprocess.TimeoutExpired:
                process.stop()
            else:
                raise AssertionError("Forgot child of exited launcher")
            process.wait(timeout=15)
            assert not process.members() and other.poll() is None
        finally:
            process.close()
    finally:
        other.close()
        try:
            assert win.WaitForSingleObject(handle, 0) == win.WAIT_OBJECT_0
        finally:
            win.CloseHandle(handle)


if __name__ == "__main__":
    verify()
    verify_test_settings()
    verify_shutdown()
    verify_first_failure()
    verify_writer_disposal()
    verify_slow_exit()
    if os.name == "nt":
        verify_owned_processes()
