"""First differences in offline Office observations and rendered documents."""
from contextlib import contextmanager
from hashlib import sha256
import json
from pathlib import Path
import traceback


def digest():
    return sha256(Path(__file__).read_bytes()).hexdigest()


class Difference(AssertionError):
    def __init__(self, **details):
        self.details = details
        super().__init__(details)


class Comparison:
    def __init__(self, **position):
        self.position = position

    def at(self, **location):
        return Comparison(**(self.position | location))

    def expect(self, field, actual, expected, *, axes=(), tolerance=None):
        if axes and isinstance(expected, (list, tuple)) and isinstance(actual, (list, tuple)):
            axis, *rest = axes
            for i, (a, b) in enumerate(zip(actual, expected), 1):
                self.at(**{axis: i}).expect(field, a, b, axes=rest, tolerance=tolerance)
            if len(actual) != len(expected):
                self.at(**{axis: min(len(actual), len(expected))+1}).expect(
                    field + " count", len(actual), len(expected))
            return
        if actual == expected and isinstance(actual, bool) == isinstance(expected, bool):
            return
        if (tolerance is not None and type(actual) in (int, float) and type(expected) in (int, float)
                and abs(actual-expected) < tolerance):
            return
        raise Difference(**self.position, field=field, expected=expected, actual=actual,
                         **({"tolerance": tolerance} if tolerance is not None else {}))

    def chart(self, actual, expected):
        for key, axes in (("series", ("series",)), ("categories", ("point",)),
                          ("values", ("point", "series"))):
            self.expect(key, actual.get(key), expected[key], axes=axes)
        self.expect("chart fields", sorted(actual), sorted(expected))

    def text(self, actual, expected):
        if actual != expected:
            offset = next((i for i, (a,b) in enumerate(zip(actual, expected)) if a != b),
                          min(len(actual), len(expected)))
            self.at(character=offset+1).expect("text", actual, expected)


@contextmanager
def comparison_report(output, report):
    report.update(result="incomplete", comparison_sha256=digest())
    output.write_text(json.dumps(report), encoding="utf8")
    try:
        yield
        report["result"] = "passed"
    except Exception as exc:
        report.update(result="failed", reason=traceback.format_exc())
        if isinstance(exc, Difference):
            report["failure"] = exc.details
        raise
    finally:
        output.write_text(json.dumps(report, indent=2), encoding="utf8")
