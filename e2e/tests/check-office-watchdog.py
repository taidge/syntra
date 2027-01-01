"""Check the first failed Office operation survives a timeout or a lost bridge."""
import hashlib
import json
from contextlib import nullcontext
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import threading
from unittest.mock import Mock, patch


class ExpireThirdImport(threading.Timer):
    opened = 0

    def start(self):
        if self.args == ("fields.csv",):
            type(self).opened += 1
            if self.opened == 3:
                # Finish stopping the test instance before UNO can start reading.
                self.interval = 0
                super().start()
                self.join()
                return
        super().start()


def interrupted_export(folder):
    import office_variants as variants

    source = folder / "imported-standard.pptx"
    source.write_bytes(b"test source")
    original = hashlib.sha256(source.read_bytes()).hexdigest()
    for step in ("export", "close source"):
        doc = Mock()
        doc.close.side_effect = ConnectionError("close source")
        if step == "export":
            doc.storeToURL.side_effect = ConnectionError("export")
        def session(observe):
            observe(Mock(return_value=doc), Mock(), Mock(), "test version")

        filters = {source.name: {"ppt": "MS PowerPoint 97"}}
        with patch.object(variants, "FILTERS", filters), patch.object(variants, "verify_content"):
            try:
                variants.generate(folder, session)
            except ConnectionError as exc:
                assert str(exc) == step
            else:
                raise AssertionError("Lost the first error")
        report = json.loads((folder/"variants/sources.json").read_bytes())
        assert report["result"] == "incomplete" and not report["samples"]
        assert report["version"] == "test version"
        assert report["pending"] == dict(step=step, source=source.name, source_sha256=original,
                                         file="sample.ppt" if step == "export" else source.name)
        assert json.loads((folder/"variants/uploads.json").read_bytes())["result"] == "incomplete"
    print("Verified export and close failures remain distinguishable")


def verify_table(verify, soffice, inputs, folder):
    from zipfile import ZipFile
    from office_observation import Observation
    from writer_downloads import on_bridge_disposed
    from impress_pages import observe_deck

    deck = folder / "nested-geometry.pptx"
    with ZipFile(inputs/deck.name) as original, ZipFile(deck, "w") as altered:
        for name in original.namelist():
            data = original.read(name)
            if name == "ppt/slides/slide1.xml":
                assert data.count(b"Tall") == 1
                data = data.replace(b"Tall", b"Changed")
            altered.writestr(name, data)

    output = folder / "mismatch.json"
    disposed = threading.Event()

    def closed(ticks):
        print("UNO bridge disposed", ticks, flush=True)
        disposed.set()

    def inspect(load, option, toolkit, version):
        on_bridge_disposed(closed)
        report = {}

        def save():
            output.write_text(json.dumps(report), encoding="utf8")

        check = Observation(load, toolkit, report, save)
        with check.open(deck, read_only=True) as doc:
            observe_deck(check, doc, "geometry", "", {})

    try:
        verify(soffice, deck, "mismatch", True, observe=inspect)
    except AssertionError as error:
        report = json.loads(output.read_bytes())
        failure = report["failure"]
        assert failure["sha256"] == hashlib.sha256(deck.read_bytes()).hexdigest()
        assert (failure["slide"], failure["shape"], failure["row"], failure["column"]) == (1, 4, 1, 3)
        assert failure["expected"] == "Tall" and failure["actual"] == "Changed", failure
        assert error.args[0]["actual"] == "Changed" and "cleanup_errors" not in report
        assert disposed.wait(5), "UNO did not report bridge disposal"
        print("Verified Impress table mismatch at slide 1, shape 4, row 1, column 3")
    else:
        raise AssertionError("Missed an altered table cell")


def hang_after_shutdown(verify, folder):
    # Simulate a bridge which never returns even after its process exits.
    runner = verify.__globals__
    runner.update(STEP_TIMEOUT=0.1, SHUTDOWN_GRACE=1)
    with patch.dict(runner, OfficeProfile=lambda **kwargs: nullcontext(folder)), \
            patch.object(runner["office_process"], "start", return_value=Mock(poll=lambda: 0, snapshot=lambda: {})), \
            patch.object(runner["uno"], "getComponentContext", threading.Event().wait):
        verify("unused", folder, "calc", True)


def verify_hard_timeout(folder):
    python = Path(sys.executable)
    if python.is_dir():  # LibreOffice on Windows reports the core directory.
        python = python.parent/"python.exe"
    result = subprocess.run([python, "-B", __file__, "--hang", folder],
                            capture_output=True, timeout=20)
    assert result.returncode and b"LibreOffice timeout in startup" in result.stdout, result
    assert b"Timeout" in result.stderr and b"hang_after_shutdown" in result.stderr, result
    print("Verified hard exit and traceback after a stuck UNO bridge")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    verify = runpy.run_path(str(Path(__file__).with_name("check-writer-revisions-lo.py")))["verify"]
    if sys.argv[1] == "--hang":
        hang_after_shutdown(verify, Path(sys.argv[2]))
        raise AssertionError("Expected hard timeout")
    with tempfile.TemporaryDirectory() as folder:
        verify_hard_timeout(Path(folder))
        interrupted_export(Path(folder).resolve())
        source = Path(folder).resolve() / "fields.csv"
        shutil.copyfile(sys.argv[2], source)
        copy = shutil.copyfile

        def change_second_file(src, dest, **kwargs):
            result = copy(src, dest, **kwargs)
            if src == source and ExpireThirdImport.opened == 1:
                dest.write_bytes(dest.read_bytes().replace(b"001,", b"002,", 1))
            return result

        with patch.object(threading, "Timer", ExpireThirdImport), patch.object(shutil, "copyfile", change_second_file):
            try:
                verify(sys.argv[1], source, "calc", True)
            except TimeoutError as exc:
                assert "fields.csv" in str(exc), exc
            else:
                raise AssertionError("Missing per-import timeout")
        report = json.loads((source.parent / "calc-evidence.json").read_text(encoding="utf-8"))
        assert report["timeout"] == source.name and report["result"] == "failed"
        assert [(c["mode"], c["result"]) for c in report["checks"]] == [
            ("infer", "passed"), ("text", "failed"), ("auto-bom", "failed")
        ], report["checks"]
        mismatch, timeout = report["checks"][1:]
        failure = mismatch["failure"]
        assert failure["file"] == source.name and failure["sha256"] == mismatch["sha256"]
        assert failure["sheet"] and failure["cell"] == "A1" and failure["field"] == "value"
        assert failure["actual"] == "002" and failure["expected"] == "001", failure
        assert timeout["failure"]["stage"] == "open"
        print("Verified Calc mismatch before per-import timeout and early stop")
        verify_table(verify, sys.argv[1], Path(sys.argv[2]).parent, source.parent)
