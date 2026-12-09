# Window and quick panel improvements: plan

Status on 2026-12-09: partly built in 4.0.0-alpha.2 (text previews and copy buttons, full height Activity and Logs, the Always online or Occasional choice per device). Not built: pinned clips, search filters, clip history in the flyout. Written 2026-12-06 against 4.0.0-alpha.1 after the owner reviewed the Overview, Activity, Devices, Logs and Settings screens in daily use. The global hotkeys work has its own plan, `HOTKEYS-AND-SHARE-PLAN.md`, and this plan builds on it.

## What the owner asked for

Every point is numbered so the build and the tests can refer to it.

| ID | Request in short |
| --- | --- |
| U-01 | Recent activity on Overview, and the Activity list, should show the start of a text clip so it can be recognised. |
| U-02 | Recent activity on Overview needs a copy button for text, images and every other kind. |
| U-03 | Improve the quick action panel, for example with subsections, and research what else belongs there. |
| U-04 | The Mark as occasional button is confusing, and the owner wants to know whether the Samsung phone and tablet are marked occasional. |
| U-05 | The Logs panel should use the full height of the window. |
| U-06 | Sensitive clips cannot be shown or copied, but the Overview should still offer copy where it is allowed. |
| U-07 | Overview shows three folder buttons that all open the same folder. Show a folder button only when it differs. |
| U-08 | Think of every minor case, with proper logging, documentation and tests. |
| U-09 | Research what people use and what is best now and for the future, with full customisation and a finished software feel. |

## What the code does today (checked)

- `activityRow` in `ui/app.js` draws Overview rows without a copy button and without any text. It shows only "Text, 27 characters" and the route. The copy button exists only when the row is clickable, which means only on the Activity screen.
- The occasional mark is a browser storage entry (`cc_quiet` in localStorage), not a setting. It belongs to one browser profile, so the Python hub's Chromium window and the Rust hub's WebView2 window each have their own list, and a reinstall or a cleared profile loses it. It is not in `config.json` and not in a backup.
- The button text names the action, not the state. When it reads "Expect always online" the device is currently occasional, and when it reads "Mark as occasional" the device is currently expected online. That is the confusion described for the Pixel. The Overview banner Dismiss button sets the same mark with no explanation of the result.
- Which devices are marked occasional cannot be read from the server, so I cannot say from the code whether the phone and tablet carry the mark. The Overview hero shows a note such as "pixel is marked occasional and offline" only when a marked device is offline, and no such note is showing, so no marked device is offline right now.
- The Logs list height is fixed by `.logwrap { height: calc(100vh - 340px) }`. That leaves unused space under the list on a tall window and cuts the list short on a small one.
- The quick action buttons are `Send clipboard to all devices`, `Screenshots`, `Camera photos` and one folder button per device. `open_folder` resolves a device folder to the screenshot folder itself when the device has no override and one subfolder per device is off. That is the owner's setup, so three buttons open the same folder. The Camera button opens a `Camera` subfolder even when camera backup is off, so it opens an empty folder that CopyClip never writes to.
- Sensitive clips carry no text or image in memory beyond the wipe timer and have no preview, so there is nothing to copy back.

## Research

Standard depth searches, mostly review and documentation pages. They gave a good feature map, and several claims are not confirmed by an official page, which is said below where it matters.

- Windows Clipboard History (Win+V) keeps 25 entries, drops older unpinned ones, keeps pinned items across restarts, and limits an item to 4 MB with text, HTML and bitmap formats ([Microsoft support](https://support.microsoft.com/en-us/help/4464215)).
- Ditto is the searchable, free history manager. CopyQ is the scriptable one with tabs and many formats. ClipboardFusion is the automation one with text scrubbing, replacement, macros and hotkeys ([TechSpot comparison](https://www.techspot.com/guides/1665-windows-clipboard-managers-tested/), [AllThings.how](https://allthings.how/8-best-clipboard-managers-for-windows)). These pages did not confirm per tool pinning or plain text paste.
- Raycast Clipboard History filters by type (text, images, files, links, emails, colours), searches as you type, shows a preview of every item, keeps history for a chosen time from one day up, has a Disabled Applications list, and offers Paste as Plain Text from an action menu ([Raycast manual](https://manual.raycast.com/clipboard-history)). Maccy is deliberately minimal with search, configurable pin and delete keys, and an ignore list by pasteboard type ([Maccy](https://apps.apple.com/us/app/maccy/id1527619437)).
- Privacy practice. Password managers mark their copies so history tools skip them (on Windows the clipboard history opt out, on macOS the concealed and transient types). It is a voluntary convention and not enforced by the system. Tools also add an app list for managers such as Bitwarden, 1Password and KeePass. Clearing the clipboard after a timer does not help if the manager keeps its own history ([CopyQ security notes](https://copyq-de.readthedocs.io/de/stable/security.html), [Bitwarden community](https://community.bitwarden.com/t/does-any-clipboard-manager-work-safely/72267), [ctrl.blog](https://www.ctrl.blog/clipboard-security.html)).
- Cross device tools. KDE Connect covers clipboard, notifications and media control. LocalSend is the file transfer pick. Phone Link is Microsoft's own ([AlternativeTo](https://alternativeto.net/software/kde-connect/)). The pages did not confirm LocalSend clipboard sync.
- Windows app design guidance asks for a visible keyboard focus, a logical tab order, accelerator keys for common actions, initial focus on the main action and never on a destructive one, standard controls, and system colours so high contrast works ([Microsoft Learn](https://learn.microsoft.com/windows/apps/design)). From general knowledge, not from those pages, WCAG 2.2 adds a 24 by 24 pixel minimum target size (2.5.8) and stronger focus appearance rules, which should be checked against the WCAG text before they are adopted.

## Design

### U-01 and U-02 Recognise a clip and copy it from any list

- Text rows show the first line of the clip, cut to about 80 characters with an ellipsis, under the title. A tooltip shows up to 500 characters. Whitespace is collapsed and control characters are dropped. The preview comes from the existing in-memory preview and obeys the `activity_previews` setting, so with previews off the row says "Preview is off" and the copy button still works.
- Image rows keep the thumbnail. A small badge shows the size and the type.
- Every row, on Overview, Activity and the flyout, gets the same two end controls. A copy button, and a more menu with Copy as plain text, Open picture, Save picture as, Delete from history and Resend to devices.
- Copy puts the item on this PC's clipboard as a local copy through the existing `POST /api/activity/<id>/copy`, and shows a toast with the item type and size. The click is logged at INFO with the id and kind only.
- The copy button is a real button with an accessible name that includes the type and the age, for example "Copy text, 27 characters, 21 minutes ago".
- Keyboard. Arrow keys move through rows, Enter copies, the menu key opens the more menu.

### U-03 Quick actions and the flyout, researched

Today's panel is one wrapping row of mixed buttons. The plan groups it and makes it smart.

| Group | Contents |
| --- | --- |
| Send | Send current clipboard to all devices, plus Send to one device from a menu. Disabled with a reason when the clipboard is empty, sensitive or blocked. |
| Sync control | Pause with the 15 minute, 1 hour and until I resume choices, Reconnect devices, Skip the next copy. |
| Folders | Only folders that differ, see U-07, in one split button with a menu. |
| History | Open Activity with a search box focused, and Pinned items. |
| Tools | Open logs, Copy diagnostics, Open settings, Open the shortcuts section. |

- Each button shows its shortcut when one is bound, using the hotkeys work.
- Quick actions can be reordered, hidden and pinned from Settings, and the choice lives in `config.json` so it survives a profile change.
- The flyout gets the same groups in compact form, plus the five most recent clips with copy buttons, so it works as the history picker that replaces Win+V.
- A sync status line at the top of the flyout names the problem in words, for example "Pixel offline for 3 minutes".

### U-04 Always online or occasional, made clear

- Rename the idea to **Availability**, with two states shown as words, **Always online** and **Occasional**. Samsung phone and tablet default to Always online. The state is shown as a pill on every device row and in the device editor.
- Replace the verb button with a two choice segmented control labelled Availability, and a line of help text under it. Always online means CopyClip reports the device as a problem when it is offline. Occasional means being offline is normal, so it is not counted in the hero or the banner, and clips for it still wait and send when it returns.
- The Overview banner button changes from Dismiss to "Treat as occasional", with a tooltip that says what it does and a toast that confirms the new state and how to undo it.
- Store it in `config.json` as `availability` on each device, `always` or `occasional`, validated in core and hot reloaded. On first start the window imports any existing `cc_quiet` entries once, writes them to the config and clears the browser entry, so nothing is lost.
- The hero note names the state in plain words, for example "Pixel is occasional and offline, so it is not counted".

### U-05 Logs use the whole window

- Make the Logs page a flex column. The toolbar and filters keep their height, the list takes the remaining height with `flex: 1` and `min-height: 0`, and the footer stays pinned under it. No fixed pixel subtraction remains.
- Related polish, each small. A wrap lines toggle. Colour for warnings and errors that also reads in high contrast. Search highlighting. A button that jumps to the newest error. Copy selected lines. Keep scroll position when the filter changes. A density choice.

### U-06 Sensitive clips

- Keep today's rule. A sensitive clip has no text, no preview and no copy button, and it never reaches the disk.
- The Overview row says what it is and what happened, for example "Sensitive clip, phone to laptop, pixel. Clears itself after 7 s", with a lock icon and no copy control, and a tooltip that explains why.
- Decision for the owner. An optional **Copy again within the clear timer** button, shown only while the wipe timer runs, would re-place the clip from memory with the same timer. It means keeping the value in memory for the timer period, which is a small widening of exposure, so it ships off by default behind a setting if it is wanted at all.

### U-07 Show a folder button only when it differs

- Add `GET /api/folders` that returns each folder with its resolved path, whether it exists, and which sources share it. The window and the tray both use it, so the logic lives once, in core.
- Rules. One Screenshots button. A Camera button only when camera backup is on and the folder is different from the screenshot folder. A device button only when its resolved folder differs from the others. When every device shares the screenshot folder the group collapses to one button with a tooltip that lists the shared sources.
- The path appears in the tooltip of each button, and a Copy path action is in the menu. When a folder does not exist yet the button says so and creates it on click.

### U-08 Minor cases to cover

- Empty states with a next step, for example no devices, no clips yet, no matching logs.
- Long text with no spaces, right to left text, emoji and combined characters in previews, and text that looks like markup, all shown as plain text with no HTML interpretation.
- A clip deleted or expired between the list and the click, a failed copy because another program holds the clipboard, and an item removed while the menu is open, each with a clear toast and no console error.
- Offline and reconnecting states while a button is pressed, with disabled buttons that explain why.
- Window sizes from the minimum up to 4K, Windows scaling of 100 to 200 percent, dark, light and high contrast.
- Time. Relative times that update, and exact times on hover, with the local zone.
- Double click and key repeat on actions that send or pause, which use the same debounce idea as the hotkeys.
- Config problems. An invalid setting shows its message next to the row. A change that needs a restart says so.

### U-09 Features worth adding, in value order

1. Pinned items that survive restarts and the history limit, with a pin button on each row.
2. Search with type filters (text, images, links, files later) and a clear filter bar, as in Raycast.
3. Retention choices, such as keep history for a day, a week or a month, and a maximum size, with a clear history button.
4. Per app exclusion. A list of programs whose copies never sync, with presets for common password managers, plus honouring the system opt out flags that password managers already set.
5. Paste as plain text, and a safe text clean up set (trim, remove formatting, change case) as explicit actions on a row.
6. Snippets, a small set of saved texts that can be copied or sent, with an optional hotkey each.
7. Quick filters for links, so a URL copied on the phone can be opened on the PC from the row.
8. Notifications as a setting. A quiet toast when a clip arrives from a device, off by default, with a do not disturb schedule.
9. Appearance customisation. Theme, accent colour, density, text size, and a reduced motion switch, all stored in the config.
10. Settings export and import, and a Copy diagnostics button that gathers version, device states and the last warnings with no secrets.
11. A command palette (Ctrl+K inside the window) that searches actions, devices and settings.
12. Onboarding for a first run, with device add steps and a test clip.
13. Update notice for new releases, once signed updates exist.

## Logging

- Log every user action with a short, stable event name at INFO and no clip content. Examples are `ui.copy id=12 kind=text`, `ui.availability device=pixel state=occasional`, `ui.folder.open which=screenshots`, `hotkey.run id=pause-toggle ok=true`.
- Log the reason when an action is refused or fails, at WARNING, and never the clip text, the key or the token.
- Add a `ui` log category so the Logs screen can filter it, and keep the existing fold of repeated lines.
- Keep the 2,000,000 byte rotation with three backups and add a size and age summary to Copy diagnostics.
- A debug level that names each UI request with its status and time, off by default.

## Data and API changes

| Change | Where |
| --- | --- |
| `availability` per device | `config.json`, core validation, hot reload |
| `ui` preferences (theme, density, quick action layout, preview length) | `config.json`, new `ui` object, hot reload |
| `GET /api/folders` | service and CONTROL-API.md |
| `GET /api/activity` adds `preview` text for text rows when previews are on | already stored, now returned and capped |
| `POST /api/activity/<id>/pin`, `DELETE /api/activity/<id>` | new, later phase |
| Hotkeys routes | already built, see the hotkeys plan |

All new keys are Rust only and the Python hub ignores them, so rollback still works.

## Phases

| Phase | Work | Check |
| --- | --- | --- |
| P1 quick fixes | U-01, U-02, U-04, U-05, U-07 and their logging | Measured in the in-app browser against the demo server at three sizes in light and dark, keyboard only pass, contrast re-measured |
| P2 panel and history | U-03 groups, flyout history list, pin, search filters, retention, per app exclusion | Black-box API tests, unit tests in core, owner live check |
| P3 customisation | Appearance and quick action layout, settings export and import, diagnostics copy, command palette | Round trip of an exported settings file, high contrast and Narrator pass |
| P4 later | Snippets, notifications, onboarding, updates, and the Quick Share plan | Separate plan each |

Docs for each phase. CONTROL-API.md for every route and field, RUNTIME.md for new config keys, README and SETUP for the visible features with fresh screenshots, an ADR for storing interface choices in the config and not in browser storage, SECURITY.md for the sensitive clip rules, and a bug file for any defect found on the way.

## Decisions for the owner

1. Should Always online or Occasional be the default for a newly added device? The plan proposes Always online.
2. Is the optional Copy again for sensitive clips wanted at all, or should sensitive clips stay uncopyable for good?
3. Which of the U-09 features matter first, so P2 is ordered by the owner's use?
4. Are notifications for arriving clips wanted, or does the tray tooltip suffice?

## Layout model for list screens (U-10)

Added 2026-12-06 after the owner asked that the Activity list scroll in its own container, like Logs, with the other parts staying in view. The design vocabulary came from the `design-system-principles` skill (layout, audit, harden), and the target size and focus rules from `web-standards` (WCAG 2.2, 24 pixel targets, visible focus).

- Screens that are one long list are fill pages. The toolbar, filters and footer keep their place, only the list scrolls, and the detail panel sits beside it at full height with its own scroll when it is tall. Overview, Devices and Settings stay normal scrolling pages.
- Rule. `.page.fill` takes the window height. Below 460 pixels of page height it stops shrinking and the whole main area scrolls, so a small window never clips a control.
- Date headers stick to the top of the list while it scrolls, so the day is always visible.
- The list keeps its scroll position when it refreshes, and the selected clip keeps its place.
- Adding a list screen later means adding the `fill` class to its page and a `listcol` wrapper, with no new CSS.

## Status (2026-12-06, branch feat/hotkeys)

| ID | State |
| --- | --- |
| U-01 text preview in rows | Built. First 90 characters, tooltip up to 500, none for sensitive clips or when previews are off |
| U-02 copy on every row | Built for Overview and the flyout as well as Activity. Sensitive rows show no button and say why in a tooltip |
| U-03 quick action groups, flyout history | Not built. Folders part of the panel is done through U-07 |
| U-04 availability | Built. Stored in the config, shown as words and a pill, old browser marks migrate once. ADR 0010 |
| U-05 Logs full height | Built, with the fill page layout |
| U-06 sensitive clips | Unchanged on purpose. The optional copy again is still an owner decision |
| U-07 folder buttons | Built. `GET /api/folders`, one button per distinct place, camera only when backup is on |
| U-08 minor cases, logging | Logging of availability changes added. The rest of the list is not done |
| U-09 customisation and history features | Not built. Pins, search filters, retention, per app exclusion, snippets, appearance and the command palette stay in P2 and P3 |
| U-10 fill page layout | Built for Activity and Logs |

## First paint (U-11)

Reported 2026-12-06. On every start the window showed a white rectangle for a while, in a dark theme. A WebView2 window paints white until its page is ready, and the window was shown at once.

- The main window and the flyout are created hidden and shown at the first finished page load, so no empty frame is ever visible. If a page has not finished after 4 seconds the window is shown anyway and a warning is logged, so a broken page is visible and not missing.
- `index.html` paints a solid dark or light colour before the script runs, then hands over to the Mica styling once the host is known.
- Measured on a debug build with an isolated instance. The window was created hidden, became visible about 1.5 s after the API was up, and the fallback did not fire. A release build starts faster.
- Not done. A small loading state inside the window for a slow first fetch, and a startup time budget with a timing line in the log.
