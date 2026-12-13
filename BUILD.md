# Building TypoRust

## Requirements

- Windows 10/11 x64
- Rust stable with the `x86_64-pc-windows-msvc` toolchain (tested with 1.97)
- MSVC build tools (needed for the bundled SQLite C source)

No other runtime is required. The exe has no installer and no DLL dependencies
beyond Windows and its graphics drivers (OpenGL by default, DirectX 12 optional).

## Commands

```powershell
cargo build --release              # target\release\TypoRust.exe
cargo test --release               # unit/integration tests (read fonts from C:\Windows\Fonts)
powershell -File scripts\package.ps1   # dist\TypoRust-<ver>-windows-x64(.zip), portable mode
```

Developer tools (examples):

```powershell
# Index + filter + render benchmark over installed fonts plus extra folders (read-only)
cargo run --release --example bench -- <db.sqlite> <folder> [folder ...]
# Discover local vision models; with a model name, score it on a labelled set
cargo run --release --example vision_probe -- qwen3.5:27b 20 <db.sqlite>
# Real-model batch with mid-run cancel and resume
cargo run --release --example batch_real -- <db.sqlite> qwen3.5:27b 40 45
# Write one specimen line / classification specimen to PNG
cargo run --release --example render_line -- C:\Windows\Fonts\arial.ttf 0 "Text" out.png
cargo run --release --example specimen_dump -- <db.sqlite> Arial out.png
```

Set `TYPORUST_DATA=<folder>` to point the app or examples at an isolated
settings/index folder.

## Release checklist

1. `cargo test --release` passes.
2. `scripts\package.ps1`; launch the exe from `dist\…`, check the grid,
   search and Settings.
3. Regenerate THIRD_PARTY.md if dependencies changed (the table is built from
   `cargo metadata --format-version 1`).
4. Do not include analysis artifacts or third-party fonts in the release.

## App icon

`build.rs` embeds `assets/icon.ico` into `TypoRust.exe` with the Windows SDK's
`rc.exe` (found automatically under `Windows Kits\10\bin`). Without the SDK the
build still works, just without the file icon. The icon is drawn from simple
shapes, no font files: regenerate it with `python scripts/make_icon.py assets`
(needs Pillow).
