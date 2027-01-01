"""Draws every Mnemo icon: sound bars that form an M. Run: python scripts/make-icons.py (needs Pillow).

Small sizes have their own bar layout on whole pixels, so they stay sharp in the taskbar.
"""
import io
import struct
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "src-tauri" / "icons"
VIOLET = ((143, 124, 255), (74, 58, 196))
WHITE, INK = (255, 255, 255), (26, 23, 48)

# size: (tile margin, tile radius, bars as (left, top, right, bottom))
LAYOUTS = {
    16: (0, 3.5, [(2, 3, 4, 13), (5, 4, 6, 8), (7, 6, 9, 10), (10, 4, 11, 8), (12, 3, 14, 13)]),
    20: (0, 4.5, [(3, 4, 5, 16), (6, 5, 8, 10), (9, 8, 11, 13), (12, 5, 14, 10), (15, 4, 17, 16)]),
    24: (0, 5.5, [(3, 5, 5, 19), (7, 6, 9, 12), (11, 9, 13, 15), (15, 6, 17, 12), (19, 5, 21, 19)]),
    32: (1, 7, [(4, 7, 7, 25), (9, 8, 12, 16), (14, 12, 18, 20), (20, 8, 23, 16), (25, 7, 28, 25)]),
    512: (24, 108, [(104, 128, 148, 384), (169, 152, 213, 276), (234, 210, 278, 334), (299, 152, 343, 276), (364, 128, 408, 384)]),
}


def draw(size, colours=VIOLET, bars=WHITE, layout=None):
    grid = layout or (size if size in LAYOUTS else 512)
    margin, radius, rects = LAYOUTS[grid]
    over = 8 if size <= 64 else 4
    big = size * over
    k = big / grid

    def mask(boxes):
        m = Image.new("L", (big, big), 0)
        d = ImageDraw.Draw(m)
        for (x0, y0, x1, y1), r in boxes:
            d.rounded_rectangle((x0 * k, y0 * k, x1 * k - 1, y1 * k - 1), r * k, fill=255)
        return m.resize((size, size), Image.BOX)

    a, b = colours
    fill = Image.new("RGB", (size, size))
    span = max(1, 2 * (size - 1))
    fill.putdata([
        tuple(round(p + (q - p) * (x + y) / span) for p, q in zip(a, b))
        for y in range(size) for x in range(size)
    ])
    tile = mask([((margin, margin, grid - margin, grid - margin), radius)])
    wave = ImageChops.multiply(mask([(r, (r[2] - r[0]) / 2) for r in rects]), tile)
    out = Image.composite(Image.new("RGB", (size, size), bars), fill, wave)
    out.putalpha(tile)
    return out


def write_ico(path, sizes):
    """Each size keeps its own drawing (Pillow would rescale one picture)."""
    blobs = []
    for s in sizes:
        buf = io.BytesIO()
        draw(s).save(buf, "PNG")
        blobs.append(buf.getvalue())
    at = 6 + 16 * len(sizes)
    head = struct.pack("<HHH", 0, 1, len(sizes))
    for s, blob in zip(sizes, blobs):
        head += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(blob), at)
        at += len(blob)
    path.write_bytes(head + b"".join(blobs))


if __name__ == "__main__":
    for name, size in {"32x32": 32, "64x64": 64, "128x128": 128, "128x128@2x": 256, "icon": 512}.items():
        draw(size).save(ICONS / f"{name}.png", optimize=True)
    # 32 first: it is the one Tauri uses for the window.
    write_ico(ICONS / "icon.ico", [32, 16, 20, 24, 40, 48, 64, 128, 256])
    draw(128).save(ROOT / "docs" / "img" / "icon.png", optimize=True)
    # Next to the clock: the 16 px layout at twice the size, one colour per state.
    for state, rgb, bars in [("idle", (108, 92, 231), WHITE), ("recording", (229, 57, 53), WHITE), ("transcribing", (245, 166, 35), INK)]:
        draw(32, (rgb, rgb), bars, layout=16).save(ICONS / f"tray-{state}.png", optimize=True)
