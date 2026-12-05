# SPIKE: Rust hub with a Tauri 2 window (plan stages B1, B2 and B4)

Not a bug. This records what the Rust build on `feat/rust-hub` has been measured to do on this PC and the owner's devices, and what is still unmeasured, so the go or no-go decision rests on evidence. Figures come from the tracker ledger rows R-1 to R-10 and the 2026-11-27 window measurement.

## Clipboard (B1)

| Check | Result | Date |
| :--- | :--- | :--- |
| Real-clipboard tests (text round trip with sequence change, PNG round trip byte exact) | 2 of 2 pass | 2026-11-26 |
| Live text sync with the Tab and the S24 | 6 of 6 per device, 0.04 to 0.76 s device to PC, about 0.6 s PC to device | 2026-11-26 |
| Live image sync both ways | PC to device 346 KB in about 0.45 s, device screenshot to PC byte identical in about 3 s | 2026-11-26 |
| 1,200-cycle write and read loop under contention (the Python NULL-handle criterion) | **not run.** It writes the clipboard 1,200 times, so it needs the production tray stopped and the PC left alone for a few minutes | |

## Window and tray (B2)

| Check | Result | Date |
| :--- | :--- | :--- |
| Existing HTML UI loads in WebView2 from the loopback API | pass, `ui_connected` true | 2026-11-26 |
| Closing the window destroys it | pass. WebView2 went from 6 processes and 351 MB private to 0 within 10 s | 2026-11-27 |
| Memory | no window: 10.3 MB. Window open: worker 21.5 MB plus WebView2 351.2 MB. After close: 11.6 MB. Isolated instance without devices, PC busy | 2026-11-27 |
| No console window | pass after the subsystem fix. Two processes, no console host. A console-subsystem build died with 0xC000013A when its console closed | 2026-11-26 |
| Bad config | one "CopyClip cannot start" box, supervisor stops (exit 2) | 2026-11-26 |
| Supervisor restart after a crash | about 1 s (killed worker), about 4 s (console close) | 2026-11-26 |
| Dark tray menu, Mica backdrop | implemented (uxtheme ordinals 135 and 136, Tauri `Effect::Mica` on the main window and `Effect::Acrylic` on the flyout), seen once, not checked across theme switches | |
| Left-click debounce (BUG-022) | implemented at 600 ms, not measured | |
| 20 reopen cycles with no slow open (BUG-025 pattern) | **not run** | |
| Narrator, high contrast, DPI at 100, 150 and 200 percent | **not run.** Needs someone at the PC to switch the settings and look | |
| Flyout placed at the tray click | implemented, not checked on more than one monitor layout | |

## Single instance (B4)

The worker holds `Local\CopyClipDaemonSingleton`, the same mutex as the Python tray, so the two can never run together (seen live: a Rust start yields while Python runs). A second Rust launch forwards `--open-ui` to the running one through `/api/ui/open`. Taskbar grouping under the AppUserModelID was not checked.

## Go or no-go

Not decided. Sync behaviour matches Python on both Samsung devices and on the black-box tier (34 of 34). Before a go: the 1,200-cycle clipboard loop, the accessibility and DPI pass, and an idle-PC baseline (`docs/rust/BASELINE.md`). Those need the owner at the PC and a quiet machine.
