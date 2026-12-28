# Folio: rules for agents

Folio is a Windows-only PDF viewer and page editor in Rust: egui/eframe for the UI, PDFium (through `pdfium-render`) for PDFs.

## Setup and running

- Toolchain: Rust 1.95 (MSVC). PDFium: `powershell -NoProfile -File scripts/get-pdfium.ps1` fetches the pinned, checksum-verified `pdfium.dll` into `deps/pdfium/bin`. Development builds load it from there; a release build loads it from the folder of `folio.exe`.
- Run: `cargo build`, then start it detached so it outlives your turn: `Start-Process target\debug\folio.exe -ArgumentList '"C:\path\to\file.pdf"'`. It is a desktop app; it uses no port.
- A running `folio.exe` started from this worktree locks `target\debug\folio.exe`, so close the one you started (`Stop-Process -Id <pid>`) before you build or test. Never end `folio.exe` by name: the user may have Folio open.

## Gate and tests

- Gate (CI runs the same, and weekly): `powershell -NoProfile -File scripts/check.ps1`. It runs the dependency checks (`scripts/check-deps.ps1`: cargo-deny for vulnerable crates, and how far the pinned PDFium trails the newest release), `cargo fmt --check`, `cargo clippy --all-targets -D warnings`, a 500-line file limit, and `cargo test`.
- Limits: 100 lines per function and cognitive complexity 10 (`clippy.toml`, `[lints.clippy]` in `Cargo.toml`), 500 lines per file (`scripts/check.ps1`).
- `cargo test` runs the page-model unit tests (`src/doc.rs`), property tests that run random edit, undo and redo sequences (`tests/doc_props.rs`, fixed seed), engine tests against real PDFium (`tests/engine.rs`), and end-to-end UI tests (`tests/app.rs`, egui_kittest). End-to-end tests find widgets by their accessible label, so give every interactive widget a `widget_info` label.
- A test or manual run that starts `folio.exe` sets `APPDATA` to a scratch folder, and the process tests (`tests/exe.rs`, helpers in `tests/common/process.rs`) also use a test `FOLIO_INSTANCE_GROUP`, so the user's recent files and running Folio are never touched.

## Releases

- `scripts/build-installer.ps1` builds the setup. It runs `scripts/third-party-licenses.ps1`, which writes `target/THIRD-PARTY-LICENSES.txt`: the licenses of PDFium, the Rust crates and the fonts, which must go with every copy.
- The zip is made by hand, after `cargo build --release` and `scripts/third-party-licenses.ps1`. `Folio-<version>-windows-x64.zip` holds one folder, `Folio-<version>`, with `folio.exe` (release build), `pdfium.dll` (`deps/pdfium/bin`), `LICENSE.txt` (`LICENSE`), `PDFium-LICENSE.txt` (`deps/pdfium/LICENSE`) and `THIRD-PARTY-LICENSES.txt` (`target`). Put it in `target/installer` before you run `build-installer.ps1`, so that `SHA256SUMS.txt` lists it.

## Design rules

- Every change to a document goes through `doc::Edit` and `Document::apply`. Buttons, shortcuts, and drag and drop all use it, so undo and validation work the same everywhere. Do not change a page list directly.
- PDFium runs only on the worker thread (`src/worker.rs`). The UI never calls `engine::Library` directly.
- Saving writes a new, exclusively created temporary file and replaces the target with `ReplaceFileW` (`engine::write_atomically`); keep that, so a failed save never damages the user's file, and the file keeps its permissions and its "downloaded from the internet" mark.
- Pin new crates to versions at least 48 hours old.

## Commits

Run the gate before each commit. Keep `deps/` and `target/` out of Git.
