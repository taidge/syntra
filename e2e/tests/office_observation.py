"""Keep the first UNO mismatch independent of subsequent close errors."""
import hashlib
from pathlib import Path
from contextlib import contextmanager


def digest():
    return hashlib.sha256(Path(__file__).read_bytes()).hexdigest()


class Observation:
    def __init__(self, load, toolkit, report, save):
        self.load, self.toolkit = load, toolkit
        self.report, self.save = report, save

    def open(self, source, *, discard=False, stage="open", **options):
        self.source, self.options, self.discard = source, options, discard
        self.file = dict(file=source.name, sha256=hashlib.sha256(source.read_bytes()).hexdigest())
        self.step(stage)
        return self

    @contextmanager
    def package(self, source):
        # This block only reads ZIP/XML, never PyUNO.
        self.file = dict(file=source.name, sha256=hashlib.sha256(source.read_bytes()).hexdigest())
        self.step("package")
        try:
            yield
        except Exception as error:
            self.failed(error)
            raise
        finally:
            del self.report["position"]

    def step(self, stage, **where):
        self.report["position"] = dict(self.file, stage=stage, **where)

    def expect(self, field, actual, expected, *, tolerance=None, **where):
        if actual == expected or (tolerance is not None and abs(actual - expected) < tolerance):
            return
        self.report["position"].update(where, field=field, actual=actual, expected=expected)
        raise AssertionError(self.report["position"])

    def failed(self, error):
        failure = dict(self.report["position"], error=repr(error))
        if "failure" in self.report:
            self.report.setdefault("cleanup_errors", []).append(failure)
        else:
            self.report["failure"] = failure
        self.save()

    # A generator context manager tries to write __traceback__ on PyUNO errors.
    def __enter__(self):
        self.save()
        try:
            self.doc = self.load(self.source, **self.options)
        except Exception as error:
            self.failed(error)
            raise
        self.step("read")
        return self.doc

    def __exit__(self, kind, error, tb):
        if error is not None:
            self.failed(error)
        cleanup = None
        for stage in (("discard",) if self.discard else ()) + ("close", "drain"):
            self.step(stage)
            try:
                if stage == "discard":
                    self.doc.setModified(False)
                elif stage == "close":
                    self.doc.close(True)
                else:
                    self.toolkit.processEventsToIdle()
            except Exception as exc:
                self.failed(exc)
                if cleanup is None:
                    cleanup = exc
        self.doc = None
        del self.report["position"]
        if error is None and cleanup is not None:
            raise cleanup
