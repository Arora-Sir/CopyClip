# ADR 0005: A Tauri 2 window that hosts the existing HTML UI

- Status: accepted, supersedes the earlier native-UI answer
- Date: 2026-11-25

## Context

The window is open for minutes a day, so its value is polish, accessibility and low maintenance rather than speed. The current UI is plain HTML, CSS and JavaScript over the control API, five screens plus a flyout, with BUG-022 and BUG-024 already solved in it. It runs today in a Chromium app window, which caused BUG-025.

## Decision

The Rust worker opens the window with Tauri 2 (WebView2 on Windows). The page loads from the loopback API exactly as it does now (`http://127.0.0.1:<port>/?t=<token>#/<route>`) and gets no Tauri IPC permissions. Windows 11 Mica sits behind a transparent page background only when hosted in Tauri. Closing a window destroys it, so WebView2 processes exist only while a window is open. The tray, single-instance forwarding, autostart, dialogs and the updater come from Tauri's official plugins.

## Alternatives considered

| Criterion | Tauri 2 with the HTML UI | Native Rust UI (Slint or egui) | C# WinUI 3 |
| --- | --- | --- | --- |
| Long-term support | Tauri 2 stable, MIT or Apache, WebView2 is Microsoft's evergreen runtime | Younger toolkits, egui breaks its API between releases | First party, but a second language beside the Rust hub |
| Windows 11 look | Mica, Segoe UI Variable, Fluent styling in CSS | Slint's Fluent style is close, egui looks like egui | Most native |
| Product features | Installer, signed updater, autostart, single instance, tray, dialogs as official plugins | Built by hand | Built with MSIX or WiX, separate from the Rust build |
| Accessibility, DPI, high contrast, IME | From Chromium | Partial through AccessKit | Native |
| Codebase | One Rust workspace plus the UI that already works, shared with Python during parallel running | Five screens and the flyout rewritten | Two codebases and an IPC layer |
| Licence of the exe | MIT or Apache | Slint GPLv3, or royalty-free with a visible credit | MIT |
| RAM with the window open | Higher | Lowest | Medium |

`wry` and `tao` without Tauri were rejected because the installer, updater, tray and single instance would be rebuilt by hand. Python cannot host WebView2 without a dependency.

## Consequences

UI work during parallel running is done once and served by both daemons. Spike B2 must confirm dark tray menus, the click debounce from BUG-022, reopen speed, RAM with the window open and closed, Mica, `window.close()` from the page, downloads, `navigator.clipboard`, Narrator, high contrast and DPI scaling before the build steps depend on it.
