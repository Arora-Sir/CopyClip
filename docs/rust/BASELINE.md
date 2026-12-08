# Baseline: what the Python hub measures today

Rust is judged against these numbers, so every figure carries its source and conditions. Anything not measured says so. A projection is labelled as one.

## Measured

| What | Result | Conditions | Source |
| --- | --- | --- | --- |
| PC to phone, text | 391 ms average, 364 ms median, 317 ms best | 120 runs across 12 device pairs, Tailscale, 2026-09-04 | `docs/sessions/SESSION-2026-09-04.md`, README |
| PC to tablet via Samsung, text | 348 ms average, 319 ms median | Same run | Same |
| Phone screenshot to PC | 842 ms average, 835 ms median, 728 ms best | Same run | Same |
| Tablet screenshot to PC | 1,128 ms average, 1,082 ms median | Same run | Same |
| Pixel screenshot to PC | 1,018 ms average | Same run, Pixel online then | ARCHITECTURE.md section 6.6 |
| Device to PC write inside the hub | 0.2 ms average | Time from the device line reaching the hub to the laptop clipboard write, not end to end | README |
| Image transfer, direct TCP against adb chunks | 4.11 MB 0.39 s against 1.40 s, 10.26 MB 1.52 s against 3.20 s, 39.01 MB 4.39 s against 11.12 s, 50 MB 4.02 s against 18.03 s | Tab S10 Ultra and S24 Ultra over Tailscale, 2026-10-30 | ARCHITECTURE.md, direct stream section |
| PC to phone image over the direct stream | 270,448 bytes in 0.62 s | Live check after BUG-026, 2026-11-25 | BUG-026 file |
| NULL clipboard handle after a write | 11 misses in 800 cycles before the retry, 0 in 1,200 after | Write then read loop on this PC, 2026-11-18 | `winclip.read_text` note, tracker |
| Tray window open | 0.09 to 7.8 s per open under moderate load, was 16 to 26 s before BUG-025 | 2026-11-22, Brave app window | BUG-025 file |
| Tray restart to new window | about 2 s | 2026-11-19 | tracker |
| Largest verified text clip | 93,247 characters, byte exact | 2026-09 | README |
| Rust live latency, text | Tab to PC 0.06 to 0.76 s, S24 to PC 0.04 to 0.26 s after the device-side set, PC to S24 0.56 to 0.59 s | Rust release exe, one device enabled, 3 runs each, 2026-11-26 (R-8, R-10) | tracker |
| Rust image transfer | PC to Tab 346,515 bytes in 0.45 s over the direct stream, device screenshot to PC 302,838 bytes byte identical in about 3 s | Same runs | tracker |
| Rust process memory, no window | 10.3 MB private (supervisor and worker) | Isolated instance, no devices, no clipboard, PC CPU near 98 percent, 2026-11-27. Not comparable with a tray that has devices | tracker |
| Rust window open | worker 21.5 MB plus WebView2 351.2 MB private in 6 processes, 20 s after opening | Same instance | tracker |
| Rust window closed | worker 11.6 MB, WebView2 processes 0, 10 s after closing | Same instance | tracker |
| Python tray smoke (not a baseline) | pythonw 24.0 MB, adb 9.4 MB, Brave window 320.6 MB private | Production tray with devices, PC at 100 percent CPU, 2026-11-25 | tracker A4-1 |

## Measured with other load on the PC

These are process figures, so they depend little on the rest of the PC, but they are not the idle PC baseline the plan asks for. A background agent from another vendor kept the PC near 22 to 28 percent all session, and `tools/measure_baseline.py` was run with `--force` for each. Both runs are 10 minutes, whole process tree, window closed, three devices connected, Windows 10.0.26300, 12 cores.

| Hub | Private memory at the end | Peak | CPU, share of one core | Date |
| --- | --- | --- | --- | --- |
| Python 3.14.3 (CopyClip_Python.exe, adb, conhost) | 44.3 MB (24.8 MB for the hub itself) | 44.3 MB | 0.16 percent | 2026-12-05 |
| Rust 4.0.0-alpha.1 (CopyClip.exe, adb, conhost) | 27.7 MB (14.8 MB for the hub itself) | 34.3 MB | 0.11 percent | 2026-12-07 |

With a window open the Rust tree grew to about 403 MB private, of which the WebView2 processes were 356 MB (one reading, 2026-12-06). The window engine is the cost, not the hub, so it is started only while a window is open.

## Not measured yet

- Idle RAM of the tray process after 10 minutes, on a PC with no other load.
- Peak RAM during a 10 MB transfer.
- Cold start until `control.json` exists, and until the first device `READY`.
- PC CPU over 10 idle minutes.
- Window open time on an idle PC (BUG-025 closes on that measurement).
- Rust idle RAM and CPU with devices connected, and Rust cold start. The old study's Rust column was a projection and is not repeated here.

## How to measure

`tools/measure_baseline.py` (plan step A4) takes a launch command and records idle RAM, peak RAM, cold start and idle CPU with `GetProcessMemoryInfo` and `GetProcessTimes`. Latency and transfer time reuse `tests/benchmark_mesh_speed.py`. Run it on an idle PC: no emulators, CPU under 10 percent for a minute first. Record the Python version, Windows build and Android versions beside every number. The same tool measures the Rust exe later, and both columns go in one table here.

## Memory after use, 4.0.0-alpha.2, 2026-12-08

The earlier figures are for a freshly started app. Private memory on the owner's PC, with the PC busy (82 percent CPU) and three devices configured:

| State | Worker | Supervisor | Window engine |
| --- | --- | --- | --- |
| After about a day of use | 31.7 MB | 1.9 MB | not running |
| Window open | 17.9 MB | 1.9 MB | 177 MB in 6 processes |
| 20 s after closing the window | 12.6 MB | 1.9 MB | not running |
| After 5 more open and close cycles | 13.0 MB | 1.9 MB | not running |

Opening and closing the window does not accumulate memory. The growth to about 32 MB over a day is not explained: the text delivered that day totalled 704 characters, and recent pictures are remembered by size and hash only. Whether it levels off is not measured.

Window open time from the log, same day: main window median 1.5 s (7 samples, 1.1 to 4.0 s), flyout median 1.2 s (3 samples, 0.7 to 1.8 s).

