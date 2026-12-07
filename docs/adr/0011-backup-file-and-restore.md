# ADR 0011: One backup file, protected by a password, restored as a whole

- Status: accepted
- Date: 2026-12-07

## Context

Settings, devices, shortcuts and the pairing key live in two files in the data folder. A reinstall on a new PC means entering devices again and pairing them again. The pairing key lets its holder talk to the devices, and a settings file names the `adb` program that CopyClip runs, so a restore is a security boundary.

## Decision

- A backup is one `.ccbackup` JSON file made by a button in Settings. There is no automatic backup.
- With a password of at least 8 characters the whole file is encrypted and carries the pairing key. Encryption is AES-256-GCM with a key derived by PBKDF2-HMAC-SHA256 at 310,000 rounds, a fresh salt and nonce per file, and an authenticated header.- Without a password the file is readable and has no key. A key found in a readable file is ignored.
- Logs are optional, and a restore does not write them back. The Activity list is never saved.
- `adb`, `dex`, `key_file` and `state_dir` are left out of the file, and a restore keeps this PC's values.
- A restore replaces all other settings. It shows the devices, shortcuts and risky switches in the file first, validates them like any edit, keeps the last three copies of the old settings and key under `state/restore-safety`, then restarts.
- The control API reads and writes only absolute `.ccbackup` paths.

## Consequences

A forgotten password makes the file useless, by design. A restore on another PC needs the screenshot and camera folders checked, because those paths travel with the file. Two crates are added to the core, `aes-gcm` and `pbkdf2`. The format has a version number, and a newer version is refused. The feature is Rust only.
