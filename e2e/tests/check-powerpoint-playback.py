"""Run generated fixtures in Microsoft PowerPoint on an isolated Windows desktop."""
import json
from pathlib import Path
import sys
import tempfile
import winreg

from impress_playback import cases, sample, verify_group


def servers():
    key = r"CLSID\{91493441-5A91-11CF-8700-00AA0060263B}\LocalServer32"
    for view in (winreg.KEY_WOW64_64KEY, winreg.KEY_WOW64_32KEY):
        try:
            with winreg.OpenKey(winreg.HKEY_CLASSES_ROOT, key, 0, winreg.KEY_READ | view) as k:
                yield winreg.QueryValueEx(k, None)[0]
        except FileNotFoundError:
            continue


def verify(folder):
    # A PowerPoint ProgID may be provided by WPS. Do not start a different
    # provider or count its result as Microsoft playback.
    providers = list(servers())
    output = folder / "powerpoint"
    output.mkdir(exist_ok=True)
    summary = output / "run.json"
    result = {"result": "unavailable", "cases": []}
    def save():
        summary.write_text(json.dumps(result, indent=2), encoding="utf-8")
    save()
    if not any("powerpnt.exe" in s.lower() for s in providers):
        reason = "WPS registered" if any("wpp.exe" in s.lower() for s in providers) else "not registered"
        result["reason"] = reason
        save()
        raise SystemExit("Microsoft PowerPoint unavailable: " + reason)

    import win32com.client
    import win32api
    import win32process
    import win32gui
    import win32con

    if win32gui.FindWindow("PPTFrameClass", None):
        raise SystemExit("An existing PowerPoint window is open")
    app = win32com.client.DispatchEx("PowerPoint.Application")
    if not (Path(app.Path) / "POWERPNT.EXE").is_file() or app.Presentations.Count:
        raise SystemExit("Expected an isolated Microsoft PowerPoint instance")
    result.update(result="incomplete", version=app.Version)
    save()
    try:
        app.AutomationSecurity = 3
        app.DisplayAlerts = 1
        with tempfile.TemporaryDirectory() as tmp:
            for source in ("playback.pptx", "dependency.pptx", "cascade.pptx"):
                for path, negative in cases(folder / source, Path(tmp)):
                    deck = app.Presentations.Open(str(path), -1, 0, 0)
                    try:
                        options = deck.SlideShowSettings
                        options.ShowType = 1
                        options.ShowWithAnimation = -1
                        options.AdvanceMode = 1
                        options.LoopUntilStopped = 0
                        window = options.Run()
                        try:
                            window.Activate()
                            hwnd = win32gui.GetForegroundWindow()
                            _, pid = win32process.GetWindowThreadProcessId(hwnd)
                            proc = win32api.OpenProcess(0x410, False, pid)
                            try:
                                image = Path(win32process.GetModuleFileNameEx(proc, 0))
                                if image.name.lower() != "powerpnt.exe":
                                    raise RuntimeError("Unexpected slideshow process")
                            finally:
                                proc.Close()
                            report = output / (path.stem + "-evidence.json")
                            def advance():
                                # Target only the verified show window. Next
                                # can navigate away from a one-slide fixture.
                                assert hwnd == win32gui.GetForegroundWindow()
                                assert win32process.GetWindowThreadProcessId(hwnd)[1] == pid
                                win32gui.PostMessage(hwnd, win32con.WM_KEYDOWN, win32con.VK_SPACE, 1)
                                win32gui.PostMessage(hwnd, win32con.WM_KEYUP, win32con.VK_SPACE, 0xC0000001)
                            sample(lambda: [hwnd], advance,
                                   lambda: window.View.Slide.SlideIndex == 1,
                                   path, report, "Microsoft PowerPoint", app.Version, negative)
                            result["cases"].append(report.name)
                            save()
                        finally:
                            window.View.Exit()
                    finally:
                        deck.Close()
                verify_group(folder / source, Path(tmp), output, "Microsoft PowerPoint")
    finally:
        if not app.Presentations.Count:
            app.Quit()
    result["result"] = "passed"
    save()


if __name__ == "__main__":
    verify(Path(sys.argv[1]).resolve(strict=True))
