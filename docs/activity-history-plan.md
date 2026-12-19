# Activity history retention

## Settings and behavior

Put **Activity history** in Settings, next to the preview setting. **Save Activity on this PC** starts off. Its first Apply requires consent for encrypted Activity details and eligible text from new clips. Existing session clips stay in that session.

With saving enabled, show these controls together.

| Control | Range | Recommended |
| --- | --- | --- |
| Keep clips for | 1 to 365 days or No time limit | 7 days |
| Storage limit | 64 MB to 10 GB | 256 MB |

Use convenient slider stops, exact numeric inputs, a live value, and a **Use recommended** button. Display larger storage values in GB, with 1 GB equal to 1,000 MB. Apply stages both values together. Reducing either limit or disabling saving prompts before deleting saved entries. Show accounted storage usage and explain that the oldest entries go first when the cap is reached.

The age limit runs from the capture time in rolling 24-hour periods. The storage limit counts encrypted records, with database and journal overhead tracked separately. Apply both limits independently. No time limit still respects the storage limit. Increasing either limit only affects entries that still exist. Closing the window leaves the tray process and session history running.

## Delivery sequence

1. Save eligible Activity details and text to an encrypted, per-profile SQLite database under the profile's state folder. Keep the current 20,000-character full-text ceiling and keep sensitive entries session-only. Check age before showing or copying an entry, then prune on startup, periodically, and when limits change. Keep older saved entries reachable through pagination. Keep the database outside settings backups and imports.
2. Add a **Clear on full Windows restart** switch alongside the time and storage limits. When enabled, a verified change of boot session expires saved records independently of the other limits. Cache the verified boot identifier for the process. If verification fails, hide saved entries and keep new clips in memory until the signal recovers. Before release, verify actual Restart, Fast Startup shutdown, sleep, hibernate, and sign-out on a disposable Windows system.
3. Add **Keep image copies in Activity**, off by default. Capture eligible image bytes when routing, apply a 16 MB per-image limit, and store encrypted bytes in a child table with cascading deletion. Load the bytes directly for preview and copying. Preserve the event details when an image is too large or unavailable. Keep screenshot and camera backup files under their existing settings.
4. Verify the installer upgrade path with a disposable profile. Confirm that the database and consent survive a regular app update and that loading old Activity never resends clips.

## Failure cases and acceptance checks

- Check exact age boundaries, size tie-breaking, missing or corrupted records, no age limit, reducing both limits together, and widening a limit after earlier entries have expired.
- Confirm invalid values cannot be applied. Dragging sliders, entering values, and choosing the recommendation change only the draft. Clear history deletes both saved and current-session entries. Images and text must be served without browser caching.
- Keep clear, policy changes, and record writes serialized. Use update-only operations for late status or image writes. A callback for a removed ID must not recreate the entry.
- If storage fails, keep clipboard sync and session history working. Report failed saves and failed deletions in Settings. Never claim a destructive change succeeded before its transaction commits. A corrupt or newer-format database must remain untouched for recovery.
- Verify opt-out, flagged sensitive clips, and settings export leave no saved clipboard payload. Check journals and database files for plaintext fixture markers. Verify disabling previews permanently removes saved text and snippets while retaining eligible event details.
- Test more than 500 saved rows and search and paging across them. Clear an entry while a preview request is in flight and verify the expired content stays unavailable.
