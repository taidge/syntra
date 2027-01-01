"""Own a single isolated LibreOffice profile and process tree."""
from contextlib import ExitStack
from xml.sax.saxutils import escape
import os
import signal
import subprocess
import time


def create_profile(base, locale=None):
    # Disable both background update paths in disposable test profiles.
    # The job is a typed configuration set entry, not a plain XML node.
    user = base / "profile" / "user"
    user.mkdir(parents=True)
    language = "" if locale is None else (
        '<item oor:path="/org.openoffice.Setup/L10N">'
        '<prop oor:name="ooSetupSystemLocale" oor:op="fuse">'
        f'<value>{escape(locale)}</value></prop></item>')
    (user / "registrymodifications.xcu").write_text(
        '<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema">'
        '<item oor:path="/org.openoffice.Office.Update/Update">'
        '<prop oor:name="Enabled" oor:op="fuse"><value>false</value></prop>'
        '</item><item oor:path="/org.openoffice.Office.Jobs/Jobs/org.openoffice.Office.Jobs:Job[&apos;UpdateCheck&apos;]/Arguments">'
        '<prop oor:name="AutoCheckEnabled" oor:op="fuse" oor:type="xs:boolean"><value>false</value></prop>'
        f'</item>{language}</oor:items>', encoding="utf-8")
    return user.parent


def start(command, env=None):
    if os.name == "nt":
        return WindowsOffice(command, env)
    return UnixOffice(command, env=env, start_new_session=True)


class UnixOffice(subprocess.Popen):
    def stop(self):
        if self.poll() is not None:
            return
        try:
            os.killpg(self.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass

    def snapshot(self):
        return dict(launcher=self.pid, status=self.poll(), observed_ns=time.monotonic_ns())

    def close(self):
        self.stop()
        self.wait(timeout=5)


if os.name == "nt":
    import _winapi as win
    import ctypes as c
    from ctypes.wintypes import BOOL, DWORD, HANDLE, LARGE_INTEGER

    class BasicLimits(c.Structure):
        _fields_ = [("process_time", LARGE_INTEGER), ("job_time", LARGE_INTEGER),
                    ("flags", DWORD), ("min_set", c.c_size_t), ("max_set", c.c_size_t),
                    ("active_limit", DWORD), ("affinity", c.c_size_t), ("priority", DWORD),
                    ("scheduling", DWORD)]

    class ExtendedLimits(c.Structure):
        _fields_ = [("basic", BasicLimits), ("io", c.c_uint64 * 6), ("memory", c.c_size_t * 4)]

    kernel = c.WinDLL("kernel32", use_last_error=True)

    def api(name, result, *arguments):
        function = getattr(kernel, name)
        function.restype = result
        function.argtypes = arguments
        return function

    create = api("CreateJobObjectW", HANDLE, c.c_void_p, c.c_wchar_p)
    configure = api("SetInformationJobObject", BOOL, HANDLE, DWORD, c.c_void_p, DWORD)
    query = api("QueryInformationJobObject", BOOL, HANDLE, DWORD, c.c_void_p, DWORD, c.c_void_p)
    assign = api("AssignProcessToJobObject", BOOL, HANDLE, HANDLE)
    resume = api("ResumeThread", DWORD, HANDLE)
    terminate = api("TerminateJobObject", BOOL, HANDLE, DWORD)

    in_job = api("IsProcessInJob", BOOL, HANDLE, HANDLE, c.POINTER(BOOL))
    image = api("QueryFullProcessImageNameW", BOOL, HANDLE, DWORD, c.c_wchar_p, c.POINTER(DWORD))
    io_counters = api("GetProcessIoCounters", BOOL, HANDLE, c.POINTER(c.c_uint64))
    cycle_time = api("QueryProcessCycleTime", BOOL, HANDLE, c.POINTER(c.c_uint64))

    def activity(handle):
        counters = (c.c_uint64 * 6)()
        cycles = c.c_uint64()
        result = {}
        if io_counters(handle, counters):
            result.update(read_bytes=counters[3], write_bytes=counters[4], other_io=counters[2])
        if cycle_time(handle, c.byref(cycles)):
            result["cycles"] = cycles.value
        return result

    class WindowsOffice:
        def __init__(self, command, env):
            self.returncode = None
            self.children = {}
            with ExitStack() as stack:
                self.job = create(None, None)
                if not self.job:
                    raise c.WinError(c.get_last_error())
                stack.callback(win.CloseHandle, self.job)
                limits = ExtendedLimits()
                limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                if not configure(self.job, 9, c.byref(limits), c.sizeof(limits)):
                    raise c.WinError(c.get_last_error())
                # Assign before the launcher can create soffice.bin. Neither
                # the job nor unrelated parent handles are inherited.
                self.handle, thread, self.pid, _ = win.CreateProcess(
                    None, subprocess.list2cmdline(command), None, None, False,
                    subprocess.CREATE_NO_WINDOW | 0x4, env, None, subprocess.STARTUPINFO())
                stack.callback(win.CloseHandle, self.handle)
                try:
                    if not assign(self.job, self.handle):
                        error = c.WinError(c.get_last_error())
                        win.TerminateProcess(self.handle, 1)
                        raise error
                    if resume(thread) == 0xffffffff:
                        raise c.WinError(c.get_last_error())
                finally:
                    win.CloseHandle(thread)
                self.resources = stack.pop_all()

        def poll(self):
            if self.returncode is None and win.WaitForSingleObject(self.handle, 0) == win.WAIT_OBJECT_0:
                self.returncode = win.GetExitCodeProcess(self.handle)
            return self.returncode

        def members(self):
            # JobObjectBasicProcessIdList contains two DWORDs, then pointer-sized IDs.
            count = 8
            while True:
                buffer = c.create_string_buffer(8 + count * c.sizeof(c.c_size_t))
                if query(self.job, 3, buffer, len(buffer), None):
                    size = DWORD.from_buffer(buffer, 4).value
                    return list((c.c_size_t * size).from_buffer(buffer, 8))
                if c.get_last_error() != 234:  # ERROR_MORE_DATA
                    raise c.WinError(c.get_last_error())
                count *= 2

        def remember_children(self, members):
            for pid in members:
                if pid == self.pid or pid in self.children:
                    continue
                try:
                    handle = win.OpenProcess(win.SYNCHRONIZE | 0x1000, False, pid)
                except OSError:  # A short-lived helper may already have exited.
                    continue
                belongs = BOOL()
                if not in_job(handle, self.job, c.byref(belongs)) or not belongs.value:
                    win.CloseHandle(handle)
                    continue
                self.resources.callback(win.CloseHandle, handle)
                name = c.create_unicode_buffer(32768)
                size = DWORD(len(name))
                label = os.path.basename(name.value) if image(handle, 0, name, c.byref(size)) else None
                self.children[pid] = handle, label

        def snapshot(self):
            members = self.members()
            self.remember_children(members)
            return dict(launcher=self.pid, status=self.poll(), code=win.GetExitCodeProcess(self.handle),
                        observed_ns=time.monotonic_ns(), activity=activity(self.handle),
                        members=members, children=[
                            dict(pid=pid, name=name, code=win.GetExitCodeProcess(handle), activity=activity(handle),
                                 signalled=win.WaitForSingleObject(handle, 0) == win.WAIT_OBJECT_0)
                            for pid, (handle, name) in self.children.items()])

        def stop(self):
            # A terminated job can report no members before its children
            # have closed all handles. Keep the process objects for wait().
            self.remember_children(self.members())
            if not terminate(self.job, 1):
                raise c.WinError(c.get_last_error())

        def wait(self, timeout, changed=None):
            end = time.monotonic() + timeout
            previous, sampled = None, 0
            while (self.poll() is None or self.members() or
                   any(win.WaitForSingleObject(h, 0) != win.WAIT_OBJECT_0 for h, _ in self.children.values())):
                if changed:
                    now = self.snapshot()
                    # Keep a periodic sample even when a closing process makes
                    # no measurable progress. Ignore the timestamp itself.
                    state = {k:v for k,v in now.items() if k != "observed_ns"}
                    if previous != state or now["observed_ns"] - sampled >= 500_000_000:
                        changed("waiting", now)
                        previous, sampled = state, now["observed_ns"]
                left = end - time.monotonic()
                if left <= 0:
                    raise subprocess.TimeoutExpired("LibreOffice process tree", timeout)
                time.sleep(min(0.025, left))
            return self.returncode

        def close(self):
            # Closing a kill-on-close job initiates termination but does not
            # wait for the workers to release the temporary profile files.
            try:
                if self.poll() is None or self.members():
                    self.stop()
                self.wait(timeout=15)
            finally:
                self.resources.close()
