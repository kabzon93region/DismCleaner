"""Draw the program icon and write every format the build needs.

Design: a dark rounded tile with a window frame and a green sweep, so the icon
reads as "cleaning Windows" and stays legible at 16x16.

Outputs (all in assets/):
  appicon.ico        multi-size icon for the exe resource
  appicon_64.rgba    raw RGBA pixels for the window/taskbar icon at runtime
  appicon_preview.png  256x256 preview for humans

The script logs every step to console and to a file next to the workspace.
"""

import os
import sys
import time

from PIL import Image, ImageDraw

WORKSPACE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ASSETS = os.path.join(WORKSPACE, "dism-cleaner", "assets")
LOG_PATH = os.path.join(
    os.environ.get("TEMP", r"C:\Temp"), "dism-icon-build.log"
)

_log_file = open(LOG_PATH, "w", encoding="utf-8")
START = time.time()


def log(message: str) -> None:
    line = f"[{time.strftime('%H:%M:%S')}] {message}"
    print(line)
    _log_file.write(line + "\n")
    _log_file.flush()


# Palette: dark slate tile, near-white frame, mint sweep.
BG_TOP = (30, 42, 68, 255)
BG_BOTTOM = (22, 30, 50, 255)
FRAME = (238, 243, 250, 255)
GLASS = (44, 62, 96, 255)
SWEEP = (95, 211, 160, 255)
SWEEP_DARK = (64, 175, 128, 255)

SIZE = 1024


def rounded_tile(size: int) -> Image.Image:
    """Vertical gradient inside a rounded square with a soft border."""
    tile = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    gradient = Image.new("RGBA", (size, size), BG_TOP)
    pixels = gradient.load()
    for y in range(size):
        t = y / (size - 1)
        row = (
            int(BG_TOP[0] + (BG_BOTTOM[0] - BG_TOP[0]) * t),
            int(BG_TOP[1] + (BG_BOTTOM[1] - BG_TOP[1]) * t),
            int(BG_TOP[2] + (BG_BOTTOM[2] - BG_TOP[2]) * t),
            255,
        )
        for x in range(size):
            pixels[x, y] = row
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        (0, 0, size - 1, size - 1), radius=int(size * 0.22), fill=255
    )
    tile.paste(gradient, (0, 0), mask)
    return tile


def draw_icon(size: int) -> Image.Image:
    scale = size / 1024.0
    icon = rounded_tile(size)
    draw = ImageDraw.Draw(icon)

    def s(value: float) -> float:
        return value * scale

    # Window frame with a title bar: the thing being cleaned.
    left, top, right, bottom = s(176), s(212), s(848), s(756)
    radius = s(58)
    draw.rounded_rectangle(
        (left, top, right, bottom),
        radius=radius,
        fill=GLASS,
        outline=FRAME,
        width=max(1, int(s(36))),
    )
    bar = top + s(96)
    draw.line(
        (left + s(12), bar, right - s(12), bar), fill=FRAME, width=max(1, int(s(28)))
    )
    for index in range(2):
        cx = left + s(62) + index * s(60)
        cy = top + s(48)
        r = s(15)
        draw.ellipse((cx - r, cy - r, cx + r, cy + r), fill=FRAME)

    # Content: one line cleaned away (short), one still there.
    line_y = bar + s(104)
    draw.rounded_rectangle(
        (left + s(56), line_y, left + s(56) + s(300), line_y + s(34)),
        radius=s(17),
        fill=FRAME,
    )
    draw.rounded_rectangle(
        (left + s(56), line_y + s(92), left + s(56) + s(170), line_y + s(126)),
        radius=s(17),
        fill=(176, 194, 218, 255),
    )

    # Checkmark: the cleaning is done. Thick strokes, rounded ends.
    stroke = max(2, int(s(104)))
    points = [(s(300), s(548)), (s(462), s(700)), (s(812), s(352))]
    draw.line(points, fill=SWEEP, width=stroke, joint="curve")
    for cx, cy in (points[0], points[-1]):
        r = stroke / 2.0
        draw.ellipse((cx - r, cy - r, cx + r, cy + r), fill=SWEEP)

    # One sparkle above the checkmark: "clean".
    cx, cy, r = s(868), s(196), s(34)
    draw.ellipse((cx - r, cy - r, cx + r, cy + r), fill=SWEEP)
    return icon


def main() -> int:
    os.makedirs(ASSETS, exist_ok=True)
    log(f"рисуем иконку 1024x1024, лог: {LOG_PATH}")
    master = draw_icon(SIZE)

    preview = os.path.join(ASSETS, "appicon_preview.png")
    master.save(preview)
    log(f"превью сохранено: {preview}")

    sizes = [16, 24, 32, 48, 64, 128, 256]
    frames = []
    for size in sizes:
        frame = draw_icon(size) if size >= 48 else master.resize((size, size), Image.LANCZOS)
        frames.append(frame)
        log(f"  размер {size}x{size}: готов")
    ico_path = os.path.join(ASSETS, "appicon.ico")
    frames[-1].save(ico_path, format="ICO", sizes=[(s, s) for s in sizes])
    log(f"иконка записана: {ico_path} ({os.path.getsize(ico_path)} байт)")

    # Raw RGBA for the runtime window icon (64x64, no PNG decoder needed).
    runtime = draw_icon(64)
    rgba_path = os.path.join(ASSETS, "appicon_64.rgba")
    with open(rgba_path, "wb") as handle:
        handle.write(runtime.tobytes())
    log(f"пиксели окна записаны: {rgba_path} ({os.path.getsize(rgba_path)} байт)")

    log(f"готово за {time.time() - START:.1f} с")
    return 0


if __name__ == "__main__":
    sys.exit(main())
