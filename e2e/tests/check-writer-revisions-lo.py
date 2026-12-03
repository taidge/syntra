"""Independent Writer acceptance using LibreOffice's UNO Python.

Run with LibreOffice's Python: check-writer-revisions-lo.py SOFFICE FILE.docx native|imported
"""
import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import tempfile
import time

import uno
from com.sun.star.beans import PropertyValue
from com.sun.star.connection import NoConnectException


def option(name, value):
    result = PropertyValue()
    result.Name, result.Value = name, value
    return result


def whole_body(document):
    paragraphs = document.Text.createEnumeration()
    result = []
    while paragraphs.hasMoreElements():
        element = paragraphs.nextElement()
        if element.supportsService("com.sun.star.text.TextTable"):
            for address in element.getCellNames():
                result.append(element.getCellByName(address).String)
        else:
            result.append(element.String)
    return result


@contextmanager
def isolated_profile():
    temporary = tempfile.TemporaryDirectory(prefix="syntra-writer-review-")
    try:
        yield Path(temporary.name)
    finally:
        # Windows can release a child's memory-mapped profile files after its
        # launcher exits. Give those handles time to close before retrying.
        for attempt in range(30):
            try:
                temporary.cleanup()
                break
            except PermissionError:
                if attempt == 29:
                    raise
                time.sleep(0.2)


def verify(soffice, path, sample, accept):
    with isolated_profile() as directory:
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        address = f"socket,host=127.0.0.1,port={port};urp;StarOffice.ComponentContext"
        process = subprocess.Popen([soffice, "--headless", "--norestore", "--nodefault",
                                    "-env:UserInstallation=" + (directory / "profile").as_uri(),
                                    f"--accept={address}"],
                                   creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
                                   start_new_session=os.name != "nt")
        try:
            local = uno.getComponentContext()
            resolver = local.ServiceManager.createInstanceWithContext("com.sun.star.bridge.UnoUrlResolver", local)
            for _ in range(250):
                try:
                    context = resolver.resolve("uno:" + address)
                    break
                except NoConnectException:
                    time.sleep(0.1)
            else:
                raise RuntimeError("LibreOffice UNO did not start")
            services = context.ServiceManager
            desktop = services.createInstanceWithContext("com.sun.star.frame.Desktop", context)
            dispatcher = services.createInstanceWithContext("com.sun.star.frame.DispatchHelper", context)
            def load(file):
                doc = desktop.loadComponentFromURL(file.as_uri(), "_blank", 0, (option("Hidden", True),))
                if doc is None:
                    raise RuntimeError(f"Could not open {file}")
                return doc

            command = "Accept" if accept else "Reject"
            print(f"{command}: opening original", flush=True)
            original = directory / "source.docx"
            shutil.copyfile(path, original)
            doc = load(original)
            before = doc.Redlines.Count
            expected_count = 3 if sample == "native" else 5
            if before != expected_count:
                raise AssertionError(f"LibreOffice saw {before} pending changes; expected {expected_count}")
            dispatcher.executeDispatch(doc.CurrentController.Frame, f".uno:{command}AllTrackedChanges", "", 0, ())
            if doc.Redlines.Count:
                raise AssertionError(f"{command} left {doc.Redlines.Count} changes")
            saved = directory / f"{command}.docx"
            doc.storeAsURL(saved.as_uri(), (option("FilterName", "Office Open XML Text"),))
            doc.dispose()
            print(f"{command}: reopening saved copy", flush=True)
            reopened = load(saved)
            expected = ["Review" if sample == "native" else ("Review final" if accept else "Review draft"),
                        "North+" if accept else "North", "South" if accept else "SouthX",
                        "Milestones", "Stage!" if accept else "Stage", "End." if sample == "imported" else "End"]
            actual = whole_body(reopened)
            assert actual == expected, (command, actual, expected)
            assert reopened.Redlines.Count == 0, command
            print(f"{command}: {before} -> {reopened.Redlines.Count}, {actual}", flush=True)
        finally:
            # The profile and both files belong to this one headless instance.
            # Stop its launcher and child even if UNO is busy disposing a view.
            if process.poll() is None:
                if os.name == "nt":
                    subprocess.run(["taskkill", "/pid", str(process.pid), "/t", "/f"],
                                   stdout=subprocess.DEVNULL, check=True)
                else:
                    os.killpg(process.pid, signal.SIGTERM)
                process.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("docx", type=Path)
    parser.add_argument("sample", choices=["native", "imported", "fixture"])
    args = parser.parse_args()
    for accept in (True, False):
        verify(args.soffice, args.docx.resolve(), args.sample, accept)
