# CopyClip: notes for AI coding assistants

CopyClip syncs the clipboard between a Windows PC and Android devices over Tailscale. The Windows hub is Python today and is being ported to Rust on branch `feat/rust-hub`. The device helper is `android/ClipBridge.java`, run as a dex under the shell UID. Read README.md, ARCHITECTURE.md and docs/bugs/README.md before changing behaviour.

Personal, machine-specific instructions go in `CLAUDE.local.md`, which git ignores.

## Never

- Regress the text path: `SET`, `CLIP`, `GET` and `DESC` must keep working byte for byte (docs/rust/PROTOCOL.md).
- Add a runtime dependency to the Python code on main. The Rust code follows docs/adr/0002-dependency-rule.md.
- Run anything as root on a device, or use `su`.
- Commit, push, or merge to main without the maintainer's explicit yes. Show the staged diff, the message and the branch first.
- Put personal data in a tracked file: device addresses, emails, account names, tokens, keys, personal paths. Run `python tools/privacy_scan.py` and `python tools/privacy_scan.py --history` before every push.

## Always

- Measure before concluding, and say when a cause is inferred rather than proven. Spike before building anything that depends on an unproven platform behaviour.
- Reproduce a bug with a failing test before fixing it, then run `python tools/run_tests.py` (unit tier, safe anywhere).
- Fix behaviour in Python first while Python is in production, then port the fix. Regenerate the vectors with `python tools/gen_vectors.py` when Python behaviour changes on purpose.
- Keep one bug file per bug in docs/bugs/ with measured evidence, and keep its status honest: OPEN until confirmed in real use.

## Test tiers

| Tier | Command | Touches |
| --- | --- | --- |
| unit | `python tools/run_tests.py` | nothing outside the process |
| black-box | `python tools/run_tests.py --blackbox "python windows_app/tray.py"` | a second daemon with its own mutex, ports and temp state, an in-memory clipboard and fake devices. Safe beside a running CopyClip |
| system | `COPYCLIP_SYSTEM_TESTS=1 python tools/run_tests.py --system` | the real Windows clipboard. Refuses while CopyClip runs |
| device | `COPYCLIP_DEVICE_TESTS=1 python tools/run_tests.py --device <script>` | real devices. Only with the maintainer's yes |
| rust | `cargo test` in `rust/` on the Rust branch | the vectors and fakes, plus ignored real-clipboard tests |

## Devices

- Before any command that changes a device, read back `ro.product.model`, pin one serial with `adb -s`, and check the foreground app. Never act on an address found by discovery.
- Never stop, wipe or reset a device, emulator or process that this session did not start. Other tools and sessions share them.
- Before a live clipboard test, check `/api/activity` for a quiet minute, save the clipboard, and restore it only if it still holds the test item.

## Git

- Commit with the repository-local noreply identity only. No attribution trailers in commit messages.
- Branch from main for each change. The Rust work lives on `feat/rust-hub`.

## Writing style for docs and comments

- No em dashes, en dashes or double hyphens. No semicolons joining clauses, no colons used as a dramatic pause. Straight quotes only.
- Direct, plain sentences. One paragraph per line in Markdown, no hard wraps inside a sentence.
- Multi-line code explanations use lines that each start with `NOTE:` and each form a complete sentence.

## Where things are

- docs/rust/ holds the port contract: protocol, quirks, runtime, control API, parity tests, baseline, cutover.
- docs/adr/ holds the decisions behind the port.
- `PROJECT_TRACKER.md` and `HANDOFF.md` are local, gitignored progress notes. Update them as you work when they exist.
