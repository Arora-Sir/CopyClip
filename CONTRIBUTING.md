# Contributing

Thanks for looking. A few rules keep the project reliable, because it sits on the path of everything you copy.

## Ground rules

1. **Never regress the text-sync path.** It is used daily. A new feature is a parallel code path, not a rewrite of the proven one. The byte-level wire format is in `docs/rust/PROTOCOL.md` and pinned by the tables in `tests/vectors/`.
2. **Few dependencies.** A new crate must meet [docs/adr/0002-dependency-rule.md](docs/adr/0002-dependency-rule.md). The on-device Java helper and the Python tools use no third-party packages.
3. **Never run anything as root on a device.**
4. **Measure before you conclude**, and say when something is inferred. Spike unproven platform behaviour in `android/spike/` and write down what was measured, including what was not.
5. **Docs are part of the change.** Update `ARCHITECTURE.md` or `README.md`, and add a write-up in `docs/bugs/` for anything that needed a spike or fixed a real defect. A bug stays open until it is confirmed in real use.
6. **No personal data.** Use placeholder addresses (`100.64.0.x`) and `C:\Users\you\...` in code and docs. `python tools/privacy_scan.py` must report nothing.

## Workflow

```bash
cd rust
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build
cd ..
python tools/run_tests.py
python tools/run_tests.py --blackbox "<full path>/rust/target/debug/copyclip.exe"
python tools/privacy_scan.py
```

- Write the failing test first.
- Tests must not sleep to wait for behaviour. Poll with a deadline, or use a fake clock.
- `copyclip-core` holds no Windows or device code, and the crate boundaries enforce it.
- Keep commits small and describe the why. Run the device tier by hand for anything touching the clipboard or a device (see `tests/README.md`).

## Style

Plain, direct comments that explain why, not what. No em dashes, straight quotes only.
