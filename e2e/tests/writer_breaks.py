"""Resolve the remaining tracked run breaks in downloaded Writer documents."""
from writer_downloads import observe_downloads
from writer_review import snapshot


def observe(path, directory, load, option, toolkit, dispatcher, version):
    def actions(file):
        return ("Accept","Reject") if file.stem.endswith(("pending","partial")) else ("Open",)

    def decide(doc, action, step):
        before = snapshot(doc)
        if action != "Open":
            step("dispatch", command=action, redlines=doc.Redlines.Count)
            dispatcher.executeDispatch(doc.CurrentController.Frame, f".uno:{action}AllTrackedChanges", "", 0, ())
            toolkit.processEventsToIdle()
        remaining = doc.Redlines.Count
        step("verify", redlines=remaining)
        assert remaining == 0, (action, "remaining redlines", remaining)
        return dict(before=before, after=snapshot(doc))

    observe_downloads(path, directory, load, option, version, "breaks", __file__, decide, actions)
