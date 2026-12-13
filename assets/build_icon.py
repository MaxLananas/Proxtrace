#!/usr/bin/env python3
"""Builds the Proxtrace mark: the SVG, the PNGs, and the .ico the program carries.

The letters are not drawn here — they are extracted from a real typeface once (Liberation Sans Bold) and baked into the
path data, so the shipped files depend on no font at all. The cube is added afterwards, in the same vector pass, because
it is geometry rather than type.

    python3 assets/build_icon.py

needs fontTools, Pillow and an ImageMagick `convert` on PATH. None of them are needed to *build the program*: the
generated files are committed, and this script exists so the mark can be changed and regenerated rather than being a
picture nobody can adjust.

Why the sizes are rendered at 1024 and downsampled: ImageMagick's own 16 px rasterisation is hard-aliased, and a
hand-tuned frame for every size is a maintenance problem for a mark that should never change. One high-resolution
raster plus a proper Lanczos reduction is the best of both.
"""

from pathlib import Path
import struct
import subprocess

from fontTools.misc.transform import Transform
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from PIL import Image

HERE = Path(__file__).resolve().parent

# --- the face -------------------------------------------------------------------------------------------------------
FACE_PATH = "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"
FACE_NAME = "Liberation Sans Bold"

# --- the palette ----------------------------------------------------------------------------------------------------
BLUE = "#2F6BFF"
GREY = "#9AA3B5"
CUBE_TOP = "#6E93FF"
CUBE_LEFT = "#2F5FE0"
CUBE_RIGHT = "#1B3C96"
PLATE = "#0B0F1A"
PLATE_EDGE = "#1B2436"

# --- the layout, on a 256 grid --------------------------------------------------------------------------------------
PLATE_RADIUS = 56
CAP_HEIGHT = 124        # the full mark
SMALL_CAP = 128         # the 16/20/24 frames: no cube, so the letters get the whole square
XSQUEEZE = 0.88         # type set one-to-one is wider than a square icon wants
TRACKING = -12          # negative: the letters tuck into each other
BASELINE = 190
CUBE_HALF_W, CUBE_HALF_H, CUBE_HEIGHT = 26, 13, 32

# The frames a Windows .ico should carry. 256 is drawn by Explorer's extra-large view and by the store; 16 is the title
# bar and the taskbar on a small display; everything in between is a Windows scaling factor at some DPI.
FRAMES = [16, 20, 24, 32, 48, 64, 128, 256]
PNG_FRAMES = {128, 256}   # PNG-compressed entries above 64, DIB entries at and below: the mix Windows itself ships
SUPERSAMPLE = 1024


def glyph_path(font, char, scale, dx, dy):
    glyph_set = font.getGlyphSet()
    name = font.getBestCmap()[ord(char)]
    pen = SVGPathPen(glyph_set)
    # Font units are y-up and the grid is y-down.
    glyph_set[name].draw(TransformPen(pen, Transform(scale * XSQUEEZE, 0, 0, -scale, dx, dy)))
    return pen.getCommands()


def glyph_bounds(font, char):
    glyph_set = font.getGlyphSet()
    pen = BoundsPen(glyph_set)
    glyph_set[font.getBestCmap()[ord(char)]].draw(pen)
    return pen.bounds


def cube_svg(top_point, half_w, half_h, height):
    cx, cy = top_point
    a = (cx, cy)
    b = (cx + half_w, cy + half_h)
    c = (cx, cy + 2 * half_h)
    d = (cx - half_w, cy + half_h)
    point = lambda p: f"{p[0]:.2f},{p[1]:.2f}"
    return (
        f'<polygon points="{point(a)} {point(b)} {point(c)} {point(d)}" fill="{CUBE_TOP}"/>'
        f'<polygon points="{point(d)} {point(c)} {point((c[0], c[1] + height))} '
        f'{point((d[0], d[1] + height))}" fill="{CUBE_LEFT}"/>'
        f'<polygon points="{point(b)} {point(c)} {point((c[0], c[1] + height))} '
        f'{point((b[0], b[1] + height))}" fill="{CUBE_RIGHT}"/>'
    )


def layout(cap_height, with_cube):
    """The two paths and the cube, centred on what is drawn rather than on the font's advance widths — side bearings are
    part of a letter's design, not part of a mark, and centring on them looks off by exactly their width."""
    font = TTFont(FACE_PATH, fontNumber=0)
    upm = font["head"].unitsPerEm
    cap = getattr(font["OS/2"], "sCapHeight", 0) or int(upm * 0.7)
    scale = cap_height / cap

    p_bounds = glyph_bounds(font, "P")
    t_bounds = glyph_bounds(font, "T")
    p_width = (p_bounds[2] - p_bounds[0]) * scale * XSQUEEZE
    t_width = (t_bounds[2] - t_bounds[0]) * scale * XSQUEEZE

    p_dx = -p_bounds[0] * scale * XSQUEEZE
    t_dx = p_width + TRACKING - t_bounds[0] * scale * XSQUEEZE
    stem_right = p_width + TRACKING + t_width

    cube_cx = stem_right + 10 - CUBE_HALF_W
    cube_cy = BASELINE - CUBE_HEIGHT - 2 * CUBE_HALF_H

    if with_cube:
        left, right = min(0.0, cube_cx - CUBE_HALF_W), max(stem_right, cube_cx + CUBE_HALF_W)
        top, bottom = min(BASELINE - cap_height, cube_cy), max(
            BASELINE, cube_cy + 2 * CUBE_HALF_H + CUBE_HEIGHT
        )
    else:
        left, right, top, bottom = 0.0, stem_right, BASELINE - cap_height, BASELINE

    dx = (256 - (right - left)) / 2 - left
    dy = (256 - (bottom - top)) / 2 - top

    p_path = glyph_path(font, "P", scale, p_dx + dx, BASELINE + dy)
    t_path = glyph_path(font, "T", scale, t_dx + dx, BASELINE + dy)
    cube = (
        cube_svg((cube_cx + dx, cube_cy + dy), CUBE_HALF_W, CUBE_HALF_H, CUBE_HEIGHT) if with_cube else ""
    )
    return p_path, t_path, cube


def svg(p_path, t_path, cube):
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">\n'
        f'  <rect x="0" y="0" width="256" height="256" rx="{PLATE_RADIUS}" fill="{PLATE}"/>\n'
        f'  <rect x="0.75" y="0.75" width="254.5" height="254.5" rx="{PLATE_RADIUS - 0.75}" fill="none" '
        f'stroke="{PLATE_EDGE}" stroke-width="1.5" stroke-opacity="0.55"/>\n'
        f'  <path d="{p_path}" fill="{BLUE}"/>\n'
        f'  <path d="{t_path}" fill="{GREY}"/>\n'
        f"  {cube}\n"
        "</svg>\n"
    )


def rasterise(svg_path, size):
    """One frame, rendered large and reduced properly."""
    big = HERE / f".render-{svg_path.stem}.png"
    subprocess.run(
        ["convert", "-background", "none", str(svg_path), "-resize", f"{SUPERSAMPLE}x{SUPERSAMPLE}", str(big)],
        check=True,
    )
    image = Image.open(big).convert("RGBA")
    frame = image.resize((size, size), Image.LANCZOS)
    big.unlink()
    return frame


def icon_bytes(frames):
    """A .ico file, written by hand: PNG entries where Windows expects them and 32-bit DIB entries everywhere else. The
    DIB rows are bottom-up BGRA with an AND mask, which is what every Windows version since 95 has accepted."""
    images = []
    for size, image in frames:
        if size in PNG_FRAMES:
            buffer = __import__("io").BytesIO()
            image.save(buffer, format="PNG")
            images.append((size, buffer.getvalue()))
            continue
        pixels = image.load()
        rows = []
        for y in range(size - 1, -1, -1):  # bottom-up
            row = bytearray()
            for x in range(size):
                r, g, b, a = pixels[x, y]
                # Unpremultiplied BGRA; Windows treats a zero alpha as fully transparent.
                row += bytes((b, g, r, a))
            rows.append(bytes(row))
        mask_row = bytes(((size + 31) // 32) * 4)  # no transparent pixels the colour data has not already marked
        mask = mask_row * size
        header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, len(rows) * size, 0, 0, 0, 0)
        images.append((size, header + b"".join(rows) + mask))

    out = bytearray(struct.pack("<HHH", 0, 1, len(images)))
    offset = 6 + 16 * len(images)
    for size, data in images:
        out += struct.pack("<BBBBHHII", size if size < 256 else 0, size if size < 256 else 0, 0, 0, 1, 32,
                           len(data), offset)
        offset += len(data)
    for _, data in images:
        out += data
    return bytes(out)


def main():
    full = HERE / "logo.svg"
    small = HERE / "logo-small.svg"
    full.write_text(svg(*layout(CAP_HEIGHT, with_cube=True)))
    small.write_text(svg(*layout(SMALL_CAP, with_cube=False)))
    print(f"wrote assets/logo.svg and assets/logo-small.svg — {FACE_NAME}")

    frames = []
    for size in FRAMES:
        # Below 32 the cube is a smudge in the corner and it eats the T's foot, so those frames use the small glyph.
        source = small if size <= 24 else full
        frames.append((size, rasterise(source, size)))
        print(f"  frame {size:>3}x{size}")

    (HERE / "proxtrace.ico").write_bytes(icon_bytes(frames))
    frames[-1][1].save(HERE / "logo-256.png")
    print(f"wrote assets/proxtrace.ico ({len(FRAMES)} frames, {(HERE / 'proxtrace.ico').stat().st_size} bytes)")
    print("wrote assets/logo-256.png")


if __name__ == "__main__":
    main()
