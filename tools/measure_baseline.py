"""Measure a CopyClip build's resource use the same way for Python and Rust. Standard library only.

    python tools/measure_baseline.py --pid 1234 --minutes 10          # a running daemon, idle RAM and CPU
    python tools/measure_baseline.py --launch "python windows_app/tray.py" --minutes 2   # cold start in black-box mode

Both modes sum the whole process tree (the daemon, its adb children, and WebView2 for the Rust window), sample every second, and print one JSON object. Run on an idle PC: the tool refuses when total CPU was above 10 percent over the 10 s before it starts, unless --force is given, and records the reading either way. Results go into docs/rust/BASELINE.md with the conditions printed here.
"""

from __future__ import annotations

import argparse
import ctypes
import json
import os
import platform
import subprocess
import sys
import time
from ctypes import wintypes

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
psapi = ctypes.WinDLL("psapi", use_last_error=True)

PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
PROCESS_VM_READ = 0x0010
TH32CS_SNAPPROCESS = 0x2


class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
    _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD),
                ("PeakWorkingSetSize", ctypes.c_size_t), ("WorkingSetSize", ctypes.c_size_t),
                ("QuotaPeakPagedPoolUsage", ctypes.c_size_t), ("QuotaPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t), ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                ("PagefileUsage", ctypes.c_size_t), ("PeakPagefileUsage", ctypes.c_size_t),
                ("PrivateUsage", ctypes.c_size_t)]


class PROCESSENTRY32W(ctypes.Structure):
    _fields_ = [("dwSize", wintypes.DWORD), ("cntUsage", wintypes.DWORD), ("th32ProcessID", wintypes.DWORD),
                ("th32DefaultHeapID", ctypes.c_size_t), ("th32ModuleID", wintypes.DWORD),
                ("cntThreads", wintypes.DWORD), ("th32ParentProcessID", wintypes.DWORD),
                ("pcPriClassBase", ctypes.c_long), ("dwFlags", wintypes.DWORD), ("szExeFile", wintypes.WCHAR * 260)]


kernel32.OpenProcess.restype = wintypes.HANDLE
kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
kernel32.GetProcessTimes.argtypes = [wintypes.HANDLE] + [ctypes.POINTER(wintypes.FILETIME)] * 4
kernel32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
kernel32.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
kernel32.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
kernel32.GetSystemTimes.argtypes = [ctypes.POINTER(wintypes.FILETIME)] * 3
psapi.GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESS_MEMORY_COUNTERS_EX), wintypes.DWORD]


def _ft(ft: wintypes.FILETIME) -> int:
    return (ft.dwHighDateTime << 32) | ft.dwLowDateTime


def process_tree(root_pid: int) -> dict[int, str]:
    snap = kernel32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    entry = PROCESSENTRY32W()
    entry.dwSize = ctypes.sizeof(entry)
    parents: dict[int, int] = {}
    names: dict[int, str] = {}
    ok = kernel32.Process32FirstW(snap, ctypes.byref(entry))
    while ok:
        parents[entry.th32ProcessID] = entry.th32ParentProcessID
        names[entry.th32ProcessID] = entry.szExeFile
        ok = kernel32.Process32NextW(snap, ctypes.byref(entry))
    kernel32.CloseHandle(snap)
    tree = {root_pid} if root_pid in names else set()
    grew = True
    while grew:
        grew = False
        for pid, parent in parents.items():
            if parent in tree and pid not in tree and pid != parent:
                tree.add(pid)
                grew = True
    return {pid: names[pid] for pid in tree}


def sample(pid: int) -> tuple[int, int, int] | None:
    """(private bytes, working set, CPU 100 ns units) for one process, or None when it is gone."""
    h = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, False, pid)
    if not h:
        return None
    try:
        mem = PROCESS_MEMORY_COUNTERS_EX()
        mem.cb = ctypes.sizeof(mem)
        if not psapi.GetProcessMemoryInfo(h, ctypes.byref(mem), mem.cb):
            return None
        c, e, k, u = (wintypes.FILETIME() for _ in range(4))
        kernel32.GetProcessTimes(h, ctypes.byref(c), ctypes.byref(e), ctypes.byref(k), ctypes.byref(u))
        return mem.PrivateUsage, mem.WorkingSetSize, _ft(k) + _ft(u)
    finally:
        kernel32.CloseHandle(h)


def system_cpu_percent(seconds: float) -> float:
    def read():
        idle, kern, user = (wintypes.FILETIME() for _ in range(3))
        kernel32.GetSystemTimes(ctypes.byref(idle), ctypes.byref(kern), ctypes.byref(user))
        return _ft(idle), _ft(kern) + _ft(user)
    i0, t0 = read()
    time.sleep(seconds)
    i1, t1 = read()
    busy = (t1 - t0) - (i1 - i0)
    return round(100.0 * busy / max(1, t1 - t0), 1)


def watch(root_pid: int, minutes: float) -> dict:
    cpu_start: dict[int, int] = {}
    peak_private = peak_ws = 0
    last_private = last_ws = 0
    t_end = time.time() + minutes * 60
    cores = os.cpu_count() or 1
    started = time.time()
    names_seen: set[str] = set()
    cpu_total = 0
    by_name: dict[str, float] = {}
    while time.time() < t_end:
        tree = process_tree(root_pid)
        if not tree:
            break
        private = ws = 0
        cpu_total = 0
        by_name: dict[str, float] = {}
        for pid, name in tree.items():
            s = sample(pid)
            if s is None:
                continue
            names_seen.add(name)
            by_name[name] = round(by_name.get(name, 0.0) + s[0] / 2**20, 1)
            private += s[0]
            ws += s[1]
            cpu_start.setdefault(pid, s[2])
            cpu_total += s[2] - cpu_start[pid]
        last_private, last_ws = private, ws
        peak_private, peak_ws = max(peak_private, private), max(peak_ws, ws)
        time.sleep(1.0)
    elapsed = max(1e-6, time.time() - started)
    return {"seconds": round(elapsed, 1), "processes": sorted(names_seen), "private_mb_by_process_end": by_name,
            "private_mb_end": round(last_private / 2**20, 1), "working_set_mb_end": round(last_ws / 2**20, 1),
            "private_mb_peak": round(peak_private / 2**20, 1), "working_set_mb_peak": round(peak_ws / 2**20, 1),
            "cpu_percent_of_one_core": round(100.0 * (cpu_total / 1e7) / elapsed, 2),
            "cpu_percent_of_machine": round(100.0 * (cpu_total / 1e7) / elapsed / cores, 3)}


def launch_and_watch(command: str, minutes: float) -> dict:
    sys.path.insert(0, ROOT)
    from tests.blackbox.harness import Target
    t0 = time.perf_counter()
    target = Target(command)
    ready = round(time.perf_counter() - t0, 2)
    try:
        result = watch(target.proc.pid, minutes)
        result["cold_start_to_devices_ready_s"] = ready
        return result
    finally:
        target.stop()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    group = ap.add_mutually_exclusive_group(required=True)
    group.add_argument("--pid", type=int, help="a running daemon to watch")
    group.add_argument("--launch", metavar="COMMAND", help="start a black-box instance and watch it")
    ap.add_argument("--minutes", type=float, default=10.0)
    ap.add_argument("--force", action="store_true", help="measure even when the PC is busy")
    args = ap.parse_args()

    before = system_cpu_percent(10.0)
    conditions = {"date": time.strftime("%Y-%m-%d %H:%M"), "windows": platform.version(),
                  "python": platform.python_version(), "cpu_cores": os.cpu_count(),
                  "machine_cpu_percent_before": before}
    if before > 10.0 and not args.force:
        print(json.dumps({"refused": "PC busy, rerun when idle or pass --force", "conditions": conditions}, indent=2))
        return 2
    result = watch(args.pid, args.minutes) if args.pid else launch_and_watch(args.launch, args.minutes)
    print(json.dumps({"conditions": conditions, "result": result}, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
