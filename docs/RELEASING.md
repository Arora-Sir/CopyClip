# Releasing CopyClip

GitHub Actions builds and tests every push to `main` and every pull request (`.github/workflows/ci.yml`). A version tag builds the Windows installer and puts it in a **draft** pre-release (`.github/workflows/release.yml`). Nothing is published until the owner publishes the draft by hand.

## What CI runs

Both jobs run on `windows-latest`, because the hub uses the Win32 clipboard and the tests check real ACLs and mutexes.

| Job | Steps |
| --- | --- |
| `tools` | privacy scan of tracked files, tests of the repository tools, ClipBridge dex build (uploaded as the `clipbridge-dex` artifact) |
| `rust` | dex build (the installer bundles it), `cargo fmt --check`, `cargo clippy -D warnings` on all targets, `cargo test`, debug build, black-box tier against the Rust daemon |

Every action is pinned to a full commit SHA with its version in a comment. Dependabot proposes pin updates weekly. Before relying on a new pin, check that it exists with `gh api repos/<owner>/<action>/commits/<sha>`.

## One-time setup in the repository settings

1. Settings, Environments, New environment, name it `release`.
2. Add yourself as a required reviewer, so every release run waits for your approval before it builds.
3. Restrict the environment to tags matching `v*`.

The release needs no secrets today. When code signing or signed auto-updates are added, their secrets go into this environment, never into the repository.

## Cutting a release, step by step

1. Set the version in `rust/Cargo.toml` (`[workspace.package] version`) and in `rust/app/tauri.conf.json` (`version`). Both must match.
2. Write the notes in `.github/release-notes/<version>.md`. Follow the sections of the previous release.
3. Run the checks locally: `python tools/run_tests.py`, `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` in `rust/`, `python tools/privacy_scan.py` and `python tools/privacy_scan.py --history`.
4. Merge to `main` and wait for CI to pass on `main`.
5. Tag the merge commit and push the tag:

   ```powershell
   git tag -a v4.0.0-alpha.1 -m "Release v4.0.0-alpha.1"
   git push origin v4.0.0-alpha.1
   ```

6. Approve the `release` environment when GitHub asks. The workflow checks that the tag is on `main`, that it matches both version files and that the notes file exists, runs the tests, builds the dex and the installer, runs the black-box tier against the release exe, and creates the draft pre-release with the installer, the dex and a `.sha256` file for each.
7. Download the draft into an empty folder and check it before publishing:

   ```powershell
   gh release download v4.0.0-alpha.1 --repo Arora-Sir/CopyClip --dir release-check
   Get-FileHash release-check\CopyClip_4.0.0-alpha.1_x64-setup.exe -Algorithm SHA256
   ```

   Compare the hash with the `.sha256` file, install it, run `CopyClip.exe --import` against the old folder if needed, and check one text and one image each way on a device.
8. Publish: `gh release edit v4.0.0-alpha.1 --repo Arora-Sir/CopyClip --draft=false`. Keep alpha and beta builds as pre-releases, not Latest. For a stable version add `--prerelease=false --latest`, because the workflow creates every draft as a pre-release.

## Not set up yet

- **Code signing.** The installer is unsigned, so SmartScreen warns on first run. Signing needs a certificate (a paid one, or Azure Trusted Signing), stored as a secret in the `release` environment, and a signing step after the installer build.
- **Signed auto-updates.** The Tauri updater is not enabled. It needs a key pair made with `tauri signer generate`, the private key as a secret in the `release` environment, the public key in `tauri.conf.json`, and an update manifest uploaded with each release.
