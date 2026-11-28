# CLAUDE.md

Lokalschrift is a Windows desktop app in Rust (gpui with gpui-component) for German dictation and meeting transcripts,
all local and encrypted at rest. `PRODUCT.md` says who it's for and what it must never do, `DESIGN.md`
holds the visual system, and `README.md` (German) documents every feature with its limits.

## Commands

Rust compiles in a Docker container for `x86_64-pc-windows-gnu`. The tests then run on Windows, because
they use Windows APIs such as DPAPI. All commands run from the repo root in PowerShell.

- Build: `powershell -ExecutionPolicy Bypass -File docker\cargo.ps1 build`. The `.exe` files land in `dist\`.
- Check, which also updates `Cargo.lock`: `powershell -ExecutionPolicy Bypass -File docker\cargo.ps1 check`
- Tests: `powershell -ExecutionPolicy Bypass -File docker\test.ps1 [filter]`. Pass `--ignored` for the
  device tests, but only when asked: they open the microphone, record system audio and touch the clipboard.
- fmt and clippy, as CI runs them. `docker\cargo.ps1` appends `--target`, which `cargo fmt` rejects, so
  call the container directly:

  ```powershell
  $repo = (Get-Location).Path; docker run --rm -v "${repo}:/work" -v lokalschrift-rust-target:/target -v lokalschrift-rust-cargo:/usr/local/cargo/registry -e CARGO_TARGET_DIR=/target -w /work lokalschrift-rust sh -c "cargo fmt && cargo clippy --locked --all-targets --target x86_64-pc-windows-gnu -- -D warnings"
  ```

- Screenshots of every page, light and dark: after `docker\test.ps1` has built `dist\lokalschrift-tests.exe`,
  set `$env:LOKALSCHRIFT_RENDER_DIR` to a folder and run `dist\lokalschrift-tests.exe draw_the_pages --ignored`.
  It opens real windows off the screen, on made-up data, and copies them out with PrintWindow. When you add a
  page or a Settings section, add it to `steps` in `src/ui/screenshots.rs`.

CI (`.github/workflows/test.yml`) fails on any rustfmt difference, on any clippy warning, and on any test
failure. Run all three before saying something is done.

## Don't run the app against the real data

Lokalschrift is single-instance, and its data lives in `%LOCALAPPDATA%\Lokalschrift`. That folder is the
user's real, encrypted data. Starting a build, or a restore or migration path, touches it. Test with
`crate::test_support::temp_dir()` and `app::shared_for_tests`, and with UI tests through gpui's test context
(see `src/ui/tests.rs`: `Page` clicks and types by what controls say), not by launching the app.

## Conventions

- **Language:** everything the user sees is German and addresses them as "du". Code, comments, log lines
  and commit messages are English.
- **Comments and doc comments** say why, in plain sentences, as the existing code does. Log lines never
  contain transcript text, names or the Windows user name.
- **Errors shown to the user** are German sentences that say what happened and what to do next.
- **Data formats keep their old names:** existing data can only be read while `fova.db`, the DPAPI entropy
  and description, the audio magic `FOVAAUD1` and the `fova` HKDF labels stay exactly as they are. Never
  rename them, and don't mention the old name anywhere a user can see it. Environment variables are
  `LOKALSCHRIFT_*`.
- **README:** a change in behavior, a new limit or a new setting goes into `README.md` in the same change,
  in German, including what can go wrong.
- **Tests** are named as sentences about behavior (`a_wrong_passphrase_is_named_and_leaves_nothing_behind`).
  New behavior gets a test, and new UI gets a `src/ui/tests.rs` test where it can be driven.
- **Dependencies:** the RustCrypto crates are on their newest major versions (`aes-gcm 0.11`, `sha2 0.11`,
  `argon2 0.6`). Follow the existing call patterns, for example `Nonce::from([u8; 12])`. `gpui-pre`,
  `gpui-pre-platform` and `gpui-component` are pinned exactly, as the pair gpui-component itself uses, so bump
  them together, and replace the patched `vendor/gpui-pre-windows` and its shaders with them
  (`vendor/README.md`).
- **The window's controls** come from `src/ui/look.rs` (buttons, checkboxes, links, tabs) and
  `src/ui/fields.rs` (text fields bound to a `String`), not from gpui-component, whose own strings are
  English. Each control registers its label through `control_key`, which gives it a unique id and lets tests
  find it.

## Product rules that code must keep

These come from `PRODUCT.md`. Break one only if the user explicitly asks.

- Nothing leaves the computer unless the user chose it and is told at that moment.
- Nothing is stored in plaintext. Databases are SQLCipher, audio is AES-256-GCM in sealed blocks
  (`src/secure.rs`), and keys are wrapped with DPAPI.
- A guess from a model, or a reading Lokalschrift can't be sure of, is shown as something to check. It's
  never applied silently. When unsure, prefer the outcome that loses nothing: following Teams' mute, for
  example, treats "can't read the button" as "not muted".
- Opening the window never waits on long work, so draw from `try_store()`, not `store()`.
- A failure in one feature mustn't take dictation down.

## Map

- `src/main.rs`: startup order (data folder, single instance, putting a waiting restore in place, keys,
  `app::start`, window).
- `src/app/`: the controller thread and its `Event`s. Background workers for speech, meetings and summaries.
- `src/shell.rs`: tray icon and menu, notifications, dictation overlay, recording badge, as plain Win32 on
  their own thread.
- `src/ui/`: the gpui window, one file per page (`meetings_page`, `tasks_page`, `settings_page`,
  `backup_page`).
- `src/store/`: the SQLCipher database. `src/secure.rs`: keys, DPAPI, encrypted audio.
- `src/capture.rs`: microphone and system-audio capture. A muted meeting microphone records silence of the
  same length, to keep the tracks in sync.
- `src/detect.rs`: noticing Teams meetings from Windows audio sessions.
- `src/teams_mute.rs`: Teams' mute state, read from the accessible name of its mute button through UI
  Automation. Microsoft retired Teams' third-party device API (port 8124) on 30 June 2026, so don't try that.
- `src/backup.rs`: encrypted backups (Argon2id plus sealed AES-GCM chunks), and restores that unpack into
  `wiederherstellung\` and are put in place by the next start.
- `src/pipeline.rs`, `diarize.rs`, `speech.rs`, `whisper.rs`, `summary.rs`, `llm*.rs`: the models.
  `src/models/manifest.rs` pins every download by SHA-256.

## Releasing

Only when asked. Set `version` in `Cargo.toml`, run `docker\cargo.ps1 check` to update `Cargo.lock`, and
commit both as `Release X.Y.Z` on `main`. Then push `main`, tag `vX.Y.Z` and push the tag. The **Build and
release** workflow builds and publishes the installer. A new feature is a minor version, a fix a patch.
