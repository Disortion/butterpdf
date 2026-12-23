<p align="center">
  <img src="assets/icons/icon.svg" width="128" alt="ButterPDF — a butter-yellow document with a pat of butter">
</p>

<h1 align="center">ButterPDF</h1>

<p align="center"><strong>One executable. Every PDF. Built on MuPDF.</strong></p>

<p align="center">
  <a href="https://github.com/Disortion/butterpdf/actions/workflows/ci.yml"><img src="https://github.com/Disortion/butterpdf/actions/workflows/ci.yml/badge.svg" alt="CI (lint + tests, Linux & Windows)"></a>
  <a href="https://github.com/Disortion/butterpdf/actions/workflows/android.yml"><img src="https://github.com/Disortion/butterpdf/actions/workflows/android.yml/badge.svg" alt="Android CI (build + emulator install smoke)"></a>
  <a href="https://github.com/Disortion/butterpdf/releases"><img src="https://img.shields.io/github/v/release/Disortion/butterpdf" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/license-AGPL--3.0-blue" alt="License: AGPL-3.0">
</p>

A fast, lightweight PDF viewer for **Windows, Linux and Android** — an Edge-inspired
reading UI written in Rust, tuned for interactive whiteboards (StarBoard and
friends) and full Arabic/RTL documents. **No administrator rights needed to
install or run**, and nothing to install beside it: the MuPDF engine is
compiled straight into the binary.

## Screenshots

On Android — one native library, the same UI as the desktop, everything one
thumb away (Sepia theme):

<table>
  <tr>
    <td><img src="assets/screenshots/android-reading.jpg" width="260" alt="Reading view: a document open on the cream canvas, slim top strip, pen dock bottom-left, page dial bottom-right"></td>
    <td><img src="assets/screenshots/android-zoom.jpg" width="260" alt="Zoomed in: the page fills the screen width; tiles re-render crisp at the new scale"></td>
    <td><img src="assets/screenshots/android-page-keypad.jpg" width="260" alt="The page dial's keypad open with the page number typed and the Go key lit"></td>
  </tr>
  <tr align="center">
    <td><sub>Reading view — the toolbar stays out of the way</sub></td>
    <td><sub>Pinch-zoom — tiles re-render crisp, no placeholder blur</sub></td>
    <td><sub>Tap the dial: jump to any page, no arrows</sub></td>
  </tr>
</table>

## Why ButterPDF

Classroom and meeting-room machines are locked down: no admin, shared
accounts, sometimes aging hardware. Most PDF viewers are either
heavyweight (Edge/Adobe with services and updaters) or awkward with touch.
ButterPDF is a **single small executable that carries its own engine** — it
opens instantly, renders smoothly on integrated whiteboard GPUs, supports
multi-touch and pen annotation natively, and displays Arabic documents —
including search inside them — correctly. No DLLs beside the exe, no
runtimes, no background services, no updates nagging for admin rights.
And when there is no PDF to read at all, the whiteboard button turns the
same pen, gestures and ink into a plain writing surface — one app for the
whole lesson.

The name is the product: **PDF** + a fast, light suffix — one word, one
binary, one app to read everything.

## Features

- **Edge-style interface** — slim top strip with the zoom cluster, the
  whiteboard and settings buttons, side panel. Top-strip buttons size
  themselves to the screen (compact on a phone, full-size on a board)
  and the title yields first when space runs out. The bottom bar is
  split for the board: the **pen docks bottom-left** (press to expand
  the ink palette — tool or shape, colour, size, clear, Done — press
  again to put it away; the pen button wears the current ink colour)
  and the **page dial docks bottom-right**, compact and arrow-free.
  Familiar to anyone who has used Edge's built-in reader, at a fraction
  of the memory. Icons are Lucide, drawn as vector polylines — identical
  on every platform, regenerated from the official lucide-static SVGs
  by `scripts/gen_lucide.py` — and every button in the app carries one.
- **Whiteboards** — a top-bar button (or `Ctrl+B`) flips to a writing
  surface with no PDF behind it: an infinite dot-grid plane you pan and
  pinch around, drawn on with the same pen, highlighter, shapes (with
  connect dots) and eraser. Boards are lettered A, B, C…, travel with
  the arrows on the board ledge, each keeps its own colour, view and
  undo history, and everything saves automatically to
  `whiteboards.json` — the board survives a restart.
- **Settings page** — themes moved here as colour cards (light, dark,
  sepia, midnight; a click applies immediately), plus the rendering
  switches: **blur-free pages** (leave unpainted areas blank instead of
  an upscaled low-detail preview while tiles render), crisp scrolling
  (the in-frame tile pass) and background page prefetch. Everything
  persists in `settings.json`; old files keep their behavior.
- **Document tabs** — open a second PDF and a tab strip grows under the
  top bar (with one document the chrome stays exactly as it was). Every
  tab keeps its own scroll position, zoom, ink and find results; a
  parked tab sleeps with a small tile cache, so a handful of open PDFs
  still starts instantly and stays light. `Ctrl+T` opens a new tab,
  `Ctrl+W` closes one, `Ctrl+Tab` / `Ctrl+1..9` switch between them,
  middle-click closes, and a `+` chip is pinned at the end of the row.
- **Smooth tiled rendering** — pages render as GPU texture tiles on worker
  threads with an LRU cache, so panning and pinch-zoom (10%–600%) never
  block the UI, even on weak integrated GPUs (OpenGL/glow renderer).
  While you scroll at a steady zoom, the few newly exposed tiles render
  within the frame itself — MuPDF keeps up — so panning stays crisp
  instead of blurring into upscaled placeholders. Whole pages are
  prefetched in the background: while you read page N, the workers
  already rasterize N+1 (and N−1) at the current zoom, so a page turn
  lands on pixels that are already there — no white flash. The screen
  only repaints while something is actually moving, so an idle document
  burns no CPU.
- **Touch first** — pinch-to-zoom, two-finger pan with one-euro filtering,
  palm rejection, long-press, double-tap. Ledge targets stay finger-sized
  (44px+); the strip scales down on small screens. Tested with StarBoard
  interactive whiteboards.
- **Pen / ink** — pressure-sensitive annotation over the page, with clear
  button, plus line, arrow, rectangle, circle, triangle, diamond, star,
  heart, and cloud shape tools (a connect toggle snaps lines and shapes
  together at their dots), with undo / redo (Ctrl+Z / Ctrl+Y) in the
  top strip. Drawing stays live while the palette is open — taps on the
  floating chrome are filtered out, never inked under the buttons.
  Stroke and shape edits are saved in a companion `.butterpdf.json` file
  after an exit confirmation (drawings saved by earlier pre-rename
  releases still load). StarBoard pens just work (Windows pointer
  events).
- **Four themes** — light (Paper) by default, with dark, sepia, and
  midnight palettes, chosen on the settings page; the file dialog is the
  native one and never blocks the window.
- **Arabic & RTL** — embedded Noto Sans Arabic for UI text, BiDi-aware
  search that matches words written with or without harakat/diacritics
  and tatweel, presentation forms, and both logical- and visual-order PDF
  text layers; Arabic-Indic digits (٢٠٢٤) match ASCII (2024) either way;
  results snippets render joined correctly. Find has a built-in on-screen
  **Arabic / Latin / digits keyboard** (⌨), so boards and tablets can
  search with no physical keyboard at all.
- **No admin, ever** — per-user MSI, per-user setup EXE, or a portable
  ZIP you can run from a USB stick. All settings live in your user
  profile.

Keyboard: `Ctrl+O` open · `Ctrl+T` new tab · `Ctrl+W` close tab ·
`Ctrl+Tab` next tab · `Ctrl+Plus/−` zoom · `PgUp/PgDn` pages ·
`Ctrl+F` search · `Ctrl+G` go to page · `Ctrl+B` whiteboard ·
`Ctrl+,` settings · `Esc` close search.
No keyboard at all? The page dial opens a keypad, and find opens an
on-screen Arabic/Latin keyboard.

## Install

Grab the latest artifacts from
[Releases](https://github.com/Disortion/butterpdf/releases):

| File | What it is |
| --- | --- |
| `ButterPDF-Setup-vX.Y.Z.exe` | **Recommended (Windows).** Inno Setup installer — per-user, no admin prompt. |
| `ButterPDF-X.Y.Z-x64.msi` | Silent/scriptable per-user MSI for IT-managed rollouts (`msiexec /i ...` — no UI by design). |
| `ButterPDF-X.Y.Z-win-x64-portable.zip` | Unzip anywhere (USB stick included) and run `butterpdf.exe`. |
| `ButterPDF-X.Y.Z-linux-x64-portable.tar.gz` | **Linux.** `tar -xzf` anywhere and run `./butterpdf` — same binary on X11 and Wayland, engine compiled in. To add ButterPDF to your app menu and the PDF "Open with" list, copy `butterpdf.desktop` to `~/.local/share/applications/` (no root needed). |
| `ButterPDF-X.Y.Z-android-aarch64-release.apk` | Android arm64 phone/tablet/IWB-panel build. Register for `application/pdf` intents — "Open with → ButterPDF" from Drive, Chrome, file managers. |

Every Windows bundle is **one self-contained `butterpdf.exe`** (and the Linux tar.gz one self-contained `butterpdf` binary) (the MuPDF
engine is compiled in) plus license texts; the installer registers ButterPDF
in Windows' PDF "Open with" list without changing the default app. The APK
is the same: one `libbutterpdf.so` carrying app and engine. Settings and
layouts from a previous pre-rename install (theme, recents, saved
annotations) carry over.

## Build from source

Requires [Rust](https://rustup.rs) (1.82+), Python 3, and — because the
MuPDF engine is compiled from source — a C/C++ toolchain with `make` and
libclang (bindgen). On Linux the system-font fallback additionally needs
fontconfig headers:

```bash
# one-time, Linux hosts:
sudo apt install build-essential clang libclang-dev libfontconfig1-dev

# build & run (binary assets are fetched automatically on first build)
cargo run --release -- path/to/file.pdf
```

The assets can also be fetched manually:

```bash
python3 scripts/fetch_assets.py          # fonts + icons
python3 scripts/fetch_assets.py --fixture # + integration-test PDF
```

Run the test suite (integration tests need the fixture PDF):

```bash
python3 scripts/fetch_assets.py --fixture
cargo test
```

### Layout

```
src/
  app.rs         the egui app + document tabs (shared by every platform)
  main.rs        desktop entry point
  platform_android.rs  android_main + JNI glue (Android only)
  core/      document model, tile renderer (workers + LRU), layout, engine bootstrap
  search/    text extraction, BiDi/Arabic-aware matching
  text/      normalization, presentation-form folding, BiDi helpers
  ui/        toolbar, tabs, viewer canvas, whiteboards, settings page,
             gestures, sidebar, theme, fonts
android/    AndroidManifest + launcher mipmaps
installer/   WiX (MSI) + Inno Setup definitions
scripts/     asset fetch, icon & fixture generation, APK packaging, version checks
             (gen_lucide.py regenerates the Lucide icon table from lucide-static)
.github/     CI + release workflows (Windows, Linux, Android)
```

Architecture notes: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) ·
Android guide: [docs/ANDROID.md](docs/ANDROID.md) ·
Touch/StarBoard guide: [docs/TOUCH.md](docs/TOUCH.md)

### Building for Android

Same crate, no Java: the app is one `cdylib` (`libbutterpdf.so`) driven by the
framework's `NativeActivity`, with MuPDF compiled in. With the Android
SDK + NDK installed:

```bash
rustup target add aarch64-linux-android
python3 scripts/fetch_assets.py
python3 scripts/make_apk.py     # -> dist/ButterPDF-*-android-aarch64-release.apk
```

The cross build needs the NDK's clang on the cross-toolchain path (see the
exact environment in [docs/ANDROID.md](docs/ANDROID.md)) because the
vendored MuPDF C sources compile for the target during `cargo build`.

Full details and design notes: [docs/ANDROID.md](docs/ANDROID.md).

## How Arabic search works

PDF text layers store Arabic in two different ways depending on the
producer: *logical* order (reading order) or *visual* order (pre-shaped,
laid out left-to-right). MuPDF's structured-text extraction normalizes
most of this on its way out (and reports per-character quads in the
process). The matcher then normalizes both sides (strips harakat and
tatweel, folds presentation forms like ﺏ → ب, case-folds) and, for
purely-RTL queries, searches both the needle and its reversal — so typing
`كتاب` finds `كِتاب` and `بياتك`-order files alike. Match spans map back
to per-character boxes for on-page highlights that respect the
right-to-left reading.

## Performance notes

- Tile-based rendering: only visible tiles rasterize, at device-pixel
  resolution, on a worker pool; results land in an LRU keyed by
  (page, x, y, scale-step) with scale snapping to avoid re-render churn.
- The tile cache is capped at 32 MiB and rendering uses at most two
  workers. Cached GPU textures use additional memory, so this reduces but
  cannot guarantee total process memory on devices with only ~328 MiB
  available.
- MuPDF's own cache (decoded fonts, glyphs, images) stays modest in
  practice; the whole process promises ≤ 8% of installed RAM with a
  live memory governor shrinking caches under pressure.
- `lto = "fat"`, single codegen unit, symbol stripping — the release exe
  is small and fast to start.
- The MuPDF engine is compiled in (no engine DLL to find, load or keep in
  lockstep at update time) and its contexts are thread-local, so the
  render workers, loader and search threads all run concurrently without
  serializing on one global engine lock.

## Credits & licenses

- Application: **AGPL-3.0** (this repository). Statically linking MuPDF
  makes the whole program a combined work under the AGPL — that is the
  deal MuPDF's license offers, and it keeps the viewer free for everyone.
- [MuPDF](https://mupdf.com) engine (Artifex Software) — AGPL-3.0, built
  from source through the [mupdf-rs](https://github.com/messense/mupdf-rs)
  Rust bindings, with its third-party stack (FreeType, HarfBuzz, OpenJPEG,
  lcms2, libjpeg, jbig2dec) under their own permissive licenses.
- [Noto Sans Arabic](https://github.com/notofonts/arabic) — SIL OFL 1.1.
- [Figtree](https://github.com/erikdkennedy/figtree) and [Outfit](https://github.com/Outfitio/Outfit-Fonts) — SIL OFL 1.1.
- UI by [egui](https://github.com/emilk/egui) (Apache-2.0/MIT).
- ButterPDF was previously released as *PDFium* (Apache-2.0, powered by the
  PDFium engine loaded at runtime); v6.0.0 renamed the project and moved
  to MuPDF, relicensing accordingly.
