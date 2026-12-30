# BUG-029: The window and flyout opened empty and see-through

## Status
CLOSED on log evidence on 2026-12-30. Fixed on 2026-12-07 and checked on the owner's installed hub. The installed logs record 36 window openings, each shown after the page had painted. The logs cannot see the screen, so reopen this if an empty window appears.

## Severity
Low. Nothing was lost. On a busy PC the app looked broken for a second or more after a tray click.

## Symptom
A click on the tray icon showed a window frame with whatever was behind it visible through the client area, and the interface appeared later.

## Cause
The windows are transparent for the Mica and Acrylic backdrops, and they were created visible. Until the web engine draws its first frame, a transparent window has nothing of its own to show. The earlier `background_color` setting did not change that.

## Evidence
Three starts of an isolated debug build with the window visible from creation and page load finishing 1.0 to 2.0 seconds later. Two fixes that did not work, each checked with a screenshot of the first visible frame:
- Showing the hidden window on page load still left about 0.5 s of empty frame, because a hidden window does not draw.
- Cloaking the window instead made no difference, because the engine treats a cloaked window as covered and stops drawing.

With the final fix, saved first frames showed the complete interface, on the isolated build and on the installed one (`main window shown after 1524 ms (page painted)`).

## Fix
Each window is built hidden, cloaked with `DWMWA_CLOAK`, then shown, so it draws out of sight. `CalculateNativeWinOcclusion` is disabled in the engine arguments so the drawing happens. The page skips its entrance animation on the first screen and sets its title to `CopyClip ready` after two drawn frames, and the shell uncloaks on that title. A 5 second fallback uncloaks a window whose page never reports. The flyout ignores a focus loss while it is still cloaked, which a first version of this fix did not, and that version closed the flyout before it was ever seen. A second version focused the window again when it appeared, which took focus off the page, and the flyout then stayed open after focus moved to another window. Measured on 2026-12-07: no focus event for 12 seconds with that call, and the flyout closed 0.19 s after the focus change without it.

## Limits
- The time from click to window is unchanged. The window now appears later and complete.
- With the PC at 100 percent CPU, one run showed the panels before the text.
- Disabling occlusion calculation means a window covered by another window keeps drawing. Windows are destroyed on close, so a closed window costs nothing.

## Not verified
- A second monitor.
