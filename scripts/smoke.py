#!/usr/bin/env python3
"""The Android emulator smoke test: does what a user does.

Runs on the GitHub runner inside `reactivecircus/android-emulator-runner`
(the emulator is up and `adb` is on PATH; the runner's `script:` block
executes each line as its own `sh -c`, which is why everything here is
one Python program instead of shell lines).

What it drives, and the bug each step guards against:

1.  The classic interface starts (the pre-glass app must keep working).
2.  The Liquid Glass interface starts — the APK is force-stopped first,
    because `am start` while the activity is on top only delivers the
    intent and `android_main` never runs again (the v0.0.6 smoke "tested"
    glass this way without ever starting it). The logged welcome button
    rectangles prove glass is really drawing, not a fallback to classic.
3.  Home + back: the welcome screen must look exactly the same, text
    included — the suspend cycle used to eat the glyph atlas and every
    button label (v0.0.6 on a real device).
4.  Open a PDF through the glass file browser by tapping — taps used to
    be dead (v0.0.6): a touch's release sent PointerLeft, hover was
    cleared, and no click ever landed.
5.  Another suspend cycle, this time with pages on screen: the rendered
    pages and the bar must survive.
6.  Switch to the classic interface from the glass bar — the restart
    intent used to be implicit, threw ActivityNotFoundException, and the
    app just exited (v0.0.6).

Every step prints what it does and why; on failure the ButterPDF logcat
is dumped before the script gives up, so the CI log is diagnosable.
"""

from __future__ import annotations

import re
import struct
import subprocess
import sys
import time
import zlib

APP = "io.github.disortion.butterpdf"
ACTIVITY = f"{APP}/android.app.NativeActivity"
PDF_NAME = "butterpdf-smoke.pdf"
# The app's glass UI works in points; the emulator screen in pixels.
# `wm density` over `160` is the scale factor between them.


def sh(*args: str, check: bool = True) -> str:
    """Runs a command; returns its stdout."""
    r = subprocess.run(args, capture_output=True, text=True)
    if check and r.returncode != 0:
        raise RuntimeError(f"{' '.join(args)} failed ({r.returncode}):\n{r.stdout}\n{r.stderr}")
    return r.stdout


def adb(*args: str, check: bool = True) -> str:
    return sh("adb", *args, check=check)


def shell(cmd: str, check: bool = True) -> str:
    return adb("shell", cmd, check=check)


def logcat(clear: bool = False) -> str:
    if clear:
        adb("logcat", "-c")
    return adb("logcat", "-d", "-s", "ButterPDF:V", check=False)


def sleep(seconds: float) -> None:
    time.sleep(seconds)


def pidof() -> str:
    return shell(f"pidof {APP}", check=False).strip()


def decode_png(raw: bytes) -> tuple[tuple[int, int], bytes]:
    """A screencap PNG as (size, RGBA bytes): 8-bit RGBA, non-interlaced."""
    assert raw[:8] == b"\x89PNG\r\n\x1a\n", "screencap returned no PNG"
    pos, w, h, stride = 8, 0, 0, 0
    idat = bytearray()
    while pos < len(raw):
        (length,) = struct.unpack(">I", raw[pos : pos + 4])
        kind = raw[pos + 4 : pos + 8]
        body = raw[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            w, h, depth, ctype = struct.unpack(">IIBB", body[:10])
            assert depth == 8 and ctype == 6, f"PNG is {depth}-bit, color type {ctype}"
            stride = w * 4
        elif kind == b"IDAT":
            idat += body
        pos += 12 + length
    rows = zlib.decompress(bytes(idat))
    out = bytearray(w * h * 4)
    prev = bytearray(stride)
    p = 0
    for y in range(h):
        f = rows[p]
        p += 1
        row = bytearray(rows[p : p + stride])
        p += stride
        if f == 0:
            pass
        elif f == 1:
            for i in range(4, stride):
                row[i] = (row[i] + row[i - 4]) & 255
        elif f == 2:
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 255
        elif f == 3:
            for i in range(stride):
                a = row[i - 4] if i >= 4 else 0
                row[i] = (row[i] + ((a + prev[i]) >> 1)) & 255
        elif f == 4:
            for i in range(stride):
                a = row[i - 4] if i >= 4 else 0
                b = prev[i]
                c = prev[i - 4] if i >= 4 else 0
                paeth = a + b - c
                pa, pb, pc = abs(paeth - a), abs(paeth - b), abs(paeth - c)
                near = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                row[i] = (row[i] + near) & 255
        else:
            raise AssertionError(f"bad PNG filter {f}")
        out[y * stride : (y + 1) * stride] = row
        prev = row
    return (w, h), bytes(out)


def screenshot() -> tuple[tuple[int, int], bytes]:
    return decode_png(
        subprocess.run(
            ["adb", "exec-out", "screencap", "-p"], capture_output=True, check=True
        ).stdout
    )


def mean_diff(a: tuple[tuple[int, int], bytes], b: tuple[tuple[int, int], bytes]) -> float:
    """Mean absolute difference over sampled RGB pairs, 0..255."""
    (wa, ha), pa = a
    (wb, hb), pb = b
    assert (wa, ha) == (wb, hb), f"screenshots differ in size: {wa}x{ha} vs {wb}x{hb}"
    total = n = 0
    for i in range(0, len(pa), 16):  # every 4th pixel
        for c in range(3):
            total += abs(pa[i + c] - pb[i + c])
            n += 1
    return total / n


def screen_size() -> tuple[int, int]:
    """The emulator's screen in pixels."""
    size = shell("wm size")
    m = re.search(r"Physical size: (\d+)x(\d+)", size)
    assert m, f"cannot read the screen size from {size!r}"
    return int(m.group(1)), int(m.group(2))


def scale_factor() -> float:
    size = shell("wm size")
    density = shell("wm density")
    print(f"    {size.strip()} / {density.strip()}")
    m = re.search(r"Physical density: (\d+)", density)
    assert m, f"cannot read the display density from {density!r}"
    return int(m.group(1)) / 160.0


def latest_rect(name: str) -> tuple[float, float, float, float]:
    """The last `glass rect <name> x,y,w,h` line the app logged (points)."""
    best = None
    for line in logcat().splitlines():
        m = re.search(rf"glass rect {re.escape(name)} (\d+,\d+,\d+,\d+)$", line)
        if m:
            best = m.group(1)
    assert best, f"the app never logged a 'glass rect {name}' line — the glass UI did not draw"
    return tuple(float(v) for v in best.split(","))  # type: ignore[return-value]


def tap(rect: tuple[float, float, float, float], what: str) -> None:
    (x, y, w, h), s = rect, scale_factor()
    px, py = round((x + w / 2) * s), round((y + h / 2) * s)
    print(f"    tap {what}: points {x:.0f},{y:.0f} {w:.0f}x{h:.0f} -> pixels {px},{py}")
    shell(f"input tap {px} {py}")


def browser_row(name: str) -> tuple[float, float, float, float]:
    """The rect of the browser row named `name`, as the app logged it."""
    for line in reversed(logcat().splitlines()):
        m = re.search(rf"glass rect browser-row (\d+,\d+,\d+,\d+) {re.escape(name)}$", line)
        if m:
            return tuple(float(v) for v in m.group(1).split(","))  # type: ignore[return-value]
    raise AssertionError(f"no browser row named {name} in logcat — the browser did not list it")


def require(condition: bool, what: str) -> None:
    if not condition:
        dump_logcat()
        raise AssertionError(what)
    print(f"    ok: {what}")


def wait_pid(timeout: float = 30.0) -> str:
    end = time.time() + timeout
    while time.time() < end:
        pid = pidof()
        if pid:
            return pid
        sleep(1.0)
    dump_logcat()
    raise AssertionError(f"{APP} did not stay up")


def dump_logcat() -> None:
    print("===== ButterPDF logcat =====")
    print(logcat() or "(no ButterPDF lines)")
    print("===== crash buffer =====")
    print(adb("logcat", "-d", "-b", "crash", check=False) or "(empty)")


def smoke_pdf_bytes() -> bytes:
    """A two-page PDF with a correct xref, so no repair is needed."""
    pages = [
        b"BT /F1 64 Tf 72 700 Td (ButterPDF smoke 1) Tj ET\n"
        b"0 0 1 rg 72 100 450 500 re f\n",
        b"BT /F1 64 Tf 72 700 Td (ButterPDF smoke 2) Tj ET\n"
        b"1 0 0 rg 72 100 450 500 re f\n",
    ]
    objs: list[bytes] = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        f"<< /Type /Pages /Kids [{' '.join(f'{3 + i * 2} 0 R' for i in range(len(pages)))}] "
        f"/Count {len(pages)} >>".encode(),
    ]
    font = 3 + len(pages) * 2
    for i, content in enumerate(pages):
        objs.append(
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] "
            b"/Resources << /Font << /F1 " + str(font).encode() + b" 0 R >> >> "
            b"/Contents " + str(4 + i * 2).encode() + b" 0 R >>"
        )
        objs.append(
            f"<< /Length {len(content)} >>\nstream\n".encode() + content + b"endstream"
        )
    objs.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for n, obj in enumerate(objs, 1):
        offsets.append(len(out))
        out += f"{n} 0 obj\n".encode() + obj + b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objs) + 1}\n".encode()
    out += b"0000000000 65535 f \n"
    for off in offsets:
        out += f"{off:010d} 00000 n \n".encode()
    out += (
        f"trailer\n<< /Root 1 0 R /Size {len(objs) + 1} >>\nstartxref\n{xref}\n%%EOF\n"
    ).encode()
    return bytes(out)


def push_smoke_pdf() -> None:
    with open(f"/tmp/{PDF_NAME}", "wb") as f:
        f.write(smoke_pdf_bytes())
    sh("adb", "push", f"/tmp/{PDF_NAME}", f"/sdcard/Download/{PDF_NAME}")


def main() -> int:
    print("== 1. the classic interface starts ==")
    adb("logcat", "-c")
    # Glass is the default interface; ask for classic by name.
    shell(f"am start -n {ACTIVITY} --es ui classic")
    sleep(8)
    require(bool(pidof()), "classic: the process is up")
    require("android_main" in logcat(), "classic: android_main ran")

    print("== 2. the glass interface starts (force-stop first) ==")
    # A second am start while the activity is on top only delivers the
    # intent; android_main never runs again, so glass must start from a
    # stopped process.
    shell(f"am force-stop {APP}")
    adb("logcat", "-c")
    shell(f"am start -n {ACTIVITY} --es ui glass")
    sleep(12)
    require(bool(pidof()), "glass: the process is up")
    glass_before = screenshot()
    latest_rect("open")  # no line = glass never drew
    print("    ok: glass drew its welcome screen")

    print("== 3. home and back: the welcome screen must survive, text included ==")
    shell("input keyevent KEYCODE_HOME")
    sleep(2)
    shell(f"am start -n {ACTIVITY}")
    sleep(6)
    glass_after = screenshot()
    d = mean_diff(glass_before, glass_after)
    print(f"    resume diff {d:.2f}")
    require(d < 2.0, f"the glass welcome screen changed across a suspend cycle (diff {d:.2f}) — "
                      "text or widgets were lost")

    print("== 4. open a PDF through the glass file browser, by tapping ==")
    shell(f"appops set {APP} MANAGE_EXTERNAL_STORAGE allow")
    push_smoke_pdf()
    # The pill's Open button opens the in-app browser, which scans the
    # device for PDFs in the background; a tap can land while the glass
    # is still settling (the emulator's software renderer is slow at the
    # blur) — a user would simply tap again, so the smoke does too.
    # The All-PDFs scan walks all of shared storage, which on Android is
    # FUSE-backed and slow (a CI emulator takes tens of seconds), so the
    # row may appear long after the tap. Poll for it; re-tap only if the
    # browser never opened.
    row = None
    for attempt in range(1, 4):
        tap(latest_rect("open"), "Open")
        for _ in range(20):  # up to 40 seconds
            try:
                row = browser_row(PDF_NAME)
                break
            except AssertionError:
                sleep(2)
        if row is not None:
            print(f"    attempt {attempt}: the browser lists {PDF_NAME}")
            break
        print(f"    attempt {attempt}: the browser has not listed the PDF yet")
        require(bool(pidof()), "the process is up after the tap")
    require(row is not None, "the file browser listed the smoke PDF")
    for attempt in range(1, 4):
        tap(row, PDF_NAME)
        sleep(8)
        if "glass: opened" in logcat():
            break
        print(f"    attempt {attempt}: the row tap did not open the PDF; retrying")
        require(bool(pidof()), "the process is up after the tap")
    require("glass: opened" in logcat(), "glass: the PDF opened (pages logged)")
    with_pdf = screenshot()

    print("== 5. suspend with pages on screen: pages and bar must survive ==")
    shell("input keyevent KEYCODE_HOME")
    sleep(2)
    shell(f"am start -n {ACTIVITY}")
    sleep(6)
    d = mean_diff(with_pdf, screenshot())
    print(f"    resume diff {d:.2f}")
    require(d < 2.0, f"the open document changed across a suspend cycle (diff {d:.2f})")

    print("== 6. switch to the classic interface through the pill's settings ==")
    # The switch lives in the settings sheet: pill More -> Settings ->
    # the "Classic interface" toggle. The sheet scrolls on a small screen,
    # so a swipe may be needed before the row's rect is on screen.
    tap(latest_rect("more"), "More")
    sleep(2)
    tap(latest_rect("more-settings"), "Settings")
    sleep(3)
    # Read the row's rect while the sheet's frames are still in logcat: a
    # settled sheet does not repaint, so nothing is logged after a clear.
    try:
        first_row = latest_rect("glass-switch")
    except AssertionError as e:
        first_row = None
        print(f"    {e}")
    height = screen_size()[1]
    switch = None
    for attempt in range(4):
        try:
            row = first_row if (attempt == 0 and first_row) else latest_rect("glass-switch")
        except AssertionError as e:
            print(f"    attempt {attempt}: {e}")
            break
        if row[1] + row[3] <= height - 8.0:
            switch = row
            break
        print(f"    attempt {attempt}: the switch is below the fold; scrolling")
        shell(f"input swipe {int(screen_size()[0] / 2)} {int(height * 3 / 4)} "
              f"{int(screen_size()[0] / 2)} {int(height / 4)} 300")
        sleep(1.5)
    require(switch is not None, "the settings sheet showed the interface switch")
    # Fresh log for the restart check below.
    adb("logcat", "-c")
    tap(switch, "Classic interface switch")
    sleep(12)
    require(bool(pidof()), "switch: the process is up")
    require("android_main" in logcat(), "switch: a fresh activity started (android_main again)")
    classic = screenshot()
    d = mean_diff(with_pdf, classic)
    print(f"    ui diff {d:.2f}")
    require(d > 12.0, f"the classic interface did not take over (diff {d:.2f})")

    print("smoke: all steps passed")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except AssertionError as e:
        print(f"SMOKE FAILED: {e}")
        dump_logcat()
        sys.exit(1)
    except Exception as e:  # noqa: BLE001 — dump the logcat on any surprise
        print(f"SMOKE ERROR: {e!r}")
        dump_logcat()
        sys.exit(1)
