# ButterPDF on Android

ButterPDF ships as one native Rust library on every platform, including
Android: the same `butterpdf` crate, the same egui interface, the same
RTL/Arabic search. There is **no Java or Kotlin code in the APK** — the
entry point is the framework's `android.app.NativeActivity`, which the
`android-activity` crate bridges into our `android_main`.

Because there is no `classes.dex`, the manifest must declare
`android:hasCode="false"` — with the default (`true`) the package manager
rejects the install (`INSTALL_FAILED_INVALID_APK: code is missing`, shown
on-device as "App not installed as package appears to be invalid").

## How it fits together

```
APK (lib/arm64-v8a/)
└── libbutterpdf.so   ← the whole app (cdylib of the butterpdf crate) with the
                     MuPDF engine statically linked into it
```

1. The launcher starts `android.app.NativeActivity` (see
   `android/app/src/main/AndroidManifest.xml`).
2. NativeActivity `dlsym`s `ANativeActivity_onCreate` — provided by the
   `android-activity` crate — which spawns the app's main-loop thread and
   calls our `#[unsafe(no_mangle)] fn android_main(app: AndroidApp)`
   (`src/platform_android.rs`).
3. `android_main`:
   - routes logging to logcat (`android_logger`, tag `ButterPDF`);
   - if the app was launched from a file manager / share sheet, streams the
     PDF from its URI through the Java `ContentResolver` into persistent
     app-private storage, then opens it like a normal file;
   - streams the PDF directly to disk to avoid holding another full copy in
     memory. External opens use a new NativeActivity instance because the
     built-in NativeActivity does not expose `onNewIntent` to the Rust loop;
   - runs the same egui app as desktop via `eframe::run_native` with
     `NativeOptions.android_app`.
4. Everything after that is the platform-agnostic code in `src/app.rs`:
   toolbar, sidebar, tiles, gestures, ink, BiDi search.

The PDF engine needs no runtime loading on Android: MuPDF is compiled into
`libbutterpdf.so` (via `mupdf-sys`), and the crate installs an Android font
loader that resolves fallback fonts from `/system/fonts`.

The APK also carries the **Liquid Glass interface** (`--features glass`,
what `scripts/make_apk.py` enables): the classic egui interface with its
chrome re-drawn as liquid glass (`butterglass` paint callbacks), which runs
on the **wgpu** renderer over Vulkan (the classic interface renders
through EGL/GLES). `android_main` starts glass when the saved interface
choice (`ui_mode`, in the app's private storage) names it, or when the
launch intent carries `--es ui glass` — handy for trying it out:
`adb shell am start -n io.github.disortion.butterpdf/android.app.NativeActivity --es ui glass`.
Settings → "Liquid Glass interface" saves the choice and relaunches the
app into the other face; glass's "Classic" button goes back the same way
(an explicit launcher intent into this package with
`FLAG_ACTIVITY_CLEAR_TASK`, so the current activity finishes and a fresh
one starts — an implicit MAIN/LAUNCHER intent resolves to nothing and the
app would just exit). Both interfaces never run at once — the app is one
or the other.

The emulator smoke test (`scripts/smoke.py`, in the `install-smoke` CI
job) drives the app like a user: classic launch, glass launch (after a
force-stop — a plain `am start` while the activity is on top only
delivers the intent, `android_main` never runs again), a suspend cycle
(text must survive), opening a PDF through the glass browser by tapping
the buttons whose rectangles the app logs as `glass rect …`, and the
switch back to classic.

## Building

You need: Rust (stable) with the Android targets, the Android SDK, an NDK
(any recent; CI uses 27.0), a host C/C++ toolchain with clang/libclang
(bindgen — the MuPDF build generates bindings for the android target), and
Python 3.

```bash
rustup target add aarch64-linux-android
python3 scripts/fetch_assets.py                 # fonts + launcher mipmaps
export ANDROID_HOME=/path/to/sdk
export ANDROID_NDK_HOME=$ANDROID_HOME/ndk/27.0.12077973
# cross toolchain for the vendored MuPDF C build (cc crate) + bindgen:
NDKBIN=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin
export CC_aarch64_linux_android=$NDKBIN/aarch64-linux-android23-clang
export CXX_aarch64_linux_android=$NDKBIN/aarch64-linux-android23-clang++
export AR_aarch64_linux_android=$NDKBIN/llvm-ar
export BINDGEN_EXTRA_CLANG_ARGS=--sysroot=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/sysroot
python3 scripts/make_apk.py                     # -> dist/ButterPDF-*.apk
```

`scripts/make_apk.py` runs the whole pipeline with stock SDK tools — no
Gradle, no AndroidX, no Java sources: `aapt2 compile+link`, `cargo build
--release` (which compiles MuPDF from source for the target), `zipalign
-f 4096` (16 KB page alignment, required on Android 15+), `apksigner`.
Version code/name come from `--version`, which the release workflow sets
from the tag (releases version themselves from the tag, like the Windows
installers); without it — local builds — the APK carries the
`Cargo.toml` version. Without `ANDROID_KEYSTORE` in the
environment it signs with a generated local debug keystore, so the first
`make_apk.py` always succeeds; set the secret (upload it to the repo as
`ANDROID_KEYSTORE`/`ANDROID_KEYSTORE_PASS`) for store-ready builds.

CI (`.github/workflows/android.yml`) checks both `aarch64` and `x86_64`
targets on every push and builds + signs the release APK on `v*` tags —
including the cross-compilation environment above, wired up as job env.

## Installing on a device

```bash
adb install dist/ButterPDF-1.0.0-android-aarch64-release.apk
```

Or open the APK on the device directly (allow "install unknown apps" for
your file manager once). The app registers for `application/pdf` VIEW and
SEND intents, so "Open with → ButterPDF" works from Drive, Chrome downloads,
and file managers.

## Design notes & constraints

- **NativeActivity, not GameActivity.** Zero Java in the APK is worth more
  to this project than GameActivity's input extras; the app already has its
  own gesture state machine (`ui/gestures.rs`) and egui provides the text
  layout. Trade-off: eframe cannot use AccessKit on
  `android-native-activity`, so screen-reader accessibility is not wired
  on Android (it works on desktop).
- **Soft keyboard.** winit's Android backend delivers key events (including
  the soft-keyboard's own letter keys) with `text` payloads, so the search
  box and page box accept typing. Composing IME input (long-hold accents,
  some third-party keyboards' suggestion strip) is not forwarded by winit
  0.30 as `Ime::Commit` on Android — plain typing works, exotic composing
  does not. This is the one known input limitation.
- **Engine provenance.** MuPDF is compiled from source by `mupdf-sys`
  during the cross build (NDK clang via the `cc` crate) and linked into
  `libbutterpdf.so`. The cdylib's LOAD segments are forced to 16 KB alignment
  (`.cargo/config.toml`) so the APK passes `zipalign -f 4096` and runs on
  Android 15+. Nothing is dlopened at runtime, so the app stays updatable
  without root.
- **Storage.** PDFs opened via "Open with → ButterPDF" arrive as `content://`
  URIs and are streamed into persistent app-private storage (no permission).
  The in-app browser (toolbar → Open) lists real folders, which needs
  storage access: *All files access* on Android 11+, the *Storage*
  permission on Android 10 and below (`requestLegacyExternalStorage`).
  Both are granted on a Settings page the app opens for you
  (`platform_android::request_storage_access`); the browser polls until the
  grant lands, because a pure-native app has no `onActivityResult`. Note
  that Google Play restricts `MANAGE_EXTERNAL_STORAGE`; for a store release
  switch to the Storage Access Framework (needs a small Java helper).
- **Threading.** Same model as desktop: the UI thread only paints; tiles
  render on a worker pool (`core::render`); each thread's MuPDF context is
  thread-local, so workers open their own document handles with no
  cross-thread sharing. `android_main` returns only when eframe's event
  loop does (activity destroy), and it never calls `std::process::exit` —
  that would subvert the Activity lifecycle.
- **Settings.** The same per-user `settings.json` model; on Android the
  `directories` crate resolves it under the app's external data dir, so
  theme/sidebar state survives relaunches and uninstalls keep data
  local to the app.
