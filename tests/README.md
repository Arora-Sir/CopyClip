# CopyClip tests

Run everything that is safe with one command:

```
python tools/run_tests.py
```

## Tiers

| Tier | Where | Touches | How to run |
|------|-------|---------|------------|
| unit | `tests/unit/` and `tests/test_android_node.py` | Nothing outside the process (loopback sockets only) | `python tools/run_tests.py` |
| black-box | `tests/blackbox/` | A second daemon with its own mutex, free ports, temp state, an in-memory clipboard and two fake TCP devices | `python tools/run_tests.py --blackbox "python windows_app/tray.py"`, or any other build that accepts `--headless --no-clipboard --instance --config --logs-dir` |
| system | `test_core.py`, `test_imaging.py`, `test_sensitive_sync.py` | The real Windows clipboard, WIC, the single-instance mutex | `COPYCLIP_SYSTEM_TESTS=1 python tools/run_tests.py --system` with the tray app closed |
| system (hotkeys) | `test_rust_hotkeys_live.py` | An isolated Rust instance, and real key presses on the desktop. It waits until the keyboard and mouse are idle for 15 seconds | `COPYCLIP_SYSTEM_TESTS=1 COPYCLIP_RUST_EXE=rust/target/debug/copyclip.exe python tests/test_rust_hotkeys_live.py`. `COPYCLIP_IDLE_WAIT_S` sets how long it waits for a quiet desktop |
| device | `test_e2e.py`, `test_three_device.py`, `test_autonomous_mesh.py` and the other hardware scripts | Real phones and tablets | `COPYCLIP_DEVICE_TESTS=1 python tools/run_tests.py --device tests/test_e2e.py`. `COPYCLIP_DAEMON_CMD` swaps in another daemon build for `test_e2e.py` and `test_three_device.py` |

The system tier overwrites your clipboard, and a running CopyClip would sync those clips to your devices. The runner refuses to start it while the daemon is up. The black-box tier is safe beside a running CopyClip, because it never touches the Windows clipboard or a real device.

`tests/vectors/` holds language-neutral JSON tables generated from the Python code by `python tools/gen_vectors.py`. `tests/unit/test_vectors.py` fails when one is stale, and the Rust port replays the same files.

## Known flakiness

The unit tier occasionally reports one error in a full run when the machine is under heavy load (two such runs in 2026-11-19, 394 tests, the failing test was not captured). Repeat runs pass. To catch it, save the output with `python -m unittest discover -s tests/unit -t . > unit.txt 2>&1` and look for the `ERROR:` line. A `ConnectionResetError` traceback printed in the middle of a run is expected noise from the oversize-request hardening test, and the run still passes.

## Shared doubles

`tests/fakes.py` holds `FakeNode`, `FakeTransport` and `FakeClock`. Prefer these over new per-file fakes.

## Known-defect tests

A test decorated with `@unittest.expectedFailure` pins a defect that is documented in the plan and not fixed yet. When the fix lands, the test starts passing unexpectedly, the runner reports it, and the decorator gets removed in the same change.

## Rules for new tests

- A unit test must never touch the clipboard, a device or a fixed port. Use `FakeNode`, `FakeTransport` and the loopback helpers in `test_network.py`.
- No `time.sleep` to wait for behaviour. Poll with a deadline, or patch the clock with `FakeClock`.
- Characterisation tests (wire formats, current quirks) say so in a comment, so a deliberate behaviour change is visible in review.
