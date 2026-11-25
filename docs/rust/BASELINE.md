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

## Not measured yet

- Idle RAM of the tray process after 10 minutes.
- Peak RAM during a 10 MB transfer.
- Cold start until `control.json` exists, and until the first device `READY`.
- PC CPU over 10 idle minutes.
- Window open time on an idle PC (BUG-025 closes on that measurement).
- Any Rust figure. The old study's Rust column was a projection and is not repeated here.

## How to measure

`tools/measure_baseline.py` (plan step A4) takes a launch command and records idle RAM, peak RAM, cold start and idle CPU with `GetProcessMemoryInfo` and `GetProcessTimes`. Latency and transfer time reuse `tests/benchmark_mesh_speed.py`. Run it on an idle PC: no emulators, CPU under 10 percent for a minute first. Record the Python version, Windows build and Android versions beside every number. The same tool measures the Rust exe later, and both columns go in one table here.
