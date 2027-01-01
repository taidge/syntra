# Shared query-only Windows process and thread counters.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SyntraIo {
    [StructLayout(LayoutKind.Sequential)]
    public struct Counts {
        public ulong Reads, Writes, Other, ReadBytes, WriteBytes, OtherBytes;
    }
    [DllImport("kernel32.dll", SetLastError=true)]
    public static extern bool GetExitCodeProcess(IntPtr process, out uint code);
    [DllImport("kernel32.dll", SetLastError=true)]
    public static extern bool GetProcessIoCounters(IntPtr process, out Counts counts);
    [DllImport("kernel32.dll")]
    static extern IntPtr OpenThread(uint access, bool inherit, int tid);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll")]
    static extern int GetProcessIdOfThread(IntPtr handle);
    [DllImport("kernel32.dll")]
    static extern bool GetThreadIOPendingFlag(IntPtr handle, out bool pending);
    [DllImport("kernel32.dll")]
    static extern bool QueryThreadCycleTime(IntPtr handle, out ulong cycles);
    [DllImport("kernel32.dll")]
    static extern bool GetThreadTimes(IntPtr handle, out long created, out long end, out long kernel, out long user);

    public static object Inspect(int pid, int tid, string state) {
        var handle = OpenThread(0x40, false, tid); // THREAD_QUERY_INFORMATION
        if (handle == IntPtr.Zero) return null;
        try {
            if (GetProcessIdOfThread(handle) != pid ||
                !GetThreadTimes(handle, out long birth, out _, out _, out _)) return null;
            return new {
                tid, birth, state,
                cycles = QueryThreadCycleTime(handle, out ulong n) ? (ulong?)n : null,
                pending = GetThreadIOPendingFlag(handle, out bool flag) ? (bool?)flag : null
            };
        } finally { CloseHandle(handle); }
    }
}
'@
