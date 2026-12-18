"""Regenerate Still's Windows icon with Python and Pillow."""
from pathlib import Path
from PIL import Image, ImageDraw

SIZES = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)
S = 6
N = 256 * S


def gradient(top, bottom):
    return Image.composite(Image.new("RGB", (N, N), bottom),
                           Image.new("RGB", (N, N), top),
                           Image.linear_gradient("L").resize((N, N)))


def draw_icon(small):
    tile = gradient("#3a3946", "#14141b").convert("RGBA")
    mask = Image.new("L", tile.size)
    pen = ImageDraw.Draw(mask)
    bounds = (4*S, 4*S, N-4*S-1, N-4*S-1)
    pen.rounded_rectangle(bounds, 57*S, fill=255)
    tile.putalpha(mask)
    ImageDraw.Draw(tile).rounded_rectangle(bounds, 57*S, outline="#545360", width=2*S)

    mask = Image.new("L", tile.size)
    pen = ImageDraw.Draw(mask)
    width = (28 if small else 23) * S
    c, r = 128*S, 76*S
    lo, hi = c-r-width//2, c+r+width//2-1
    pen.arc((lo, lo, hi, hi), 270, 540, 255, width)
    pen.ellipse((lo, c-width//2, lo+width-1, c+width//2-1), 255)
    head = [(88*S, 52*S), (131*S, 22*S), (131*S, 82*S)]
    pen.polygon(head, 255)
    pen.line(head + head[:2], 255, 7*S, joint="curve")
    tile.paste(gradient("#ebdbff", "#9776ff"), mask=mask)
    radius = (34 if small else 31)*S
    ImageDraw.Draw(tile).ellipse((c-radius, c-radius, c+radius-1, c+radius-1), "white")
    return tile


if __name__ == "__main__":
    masters = [draw_icon(False), draw_icon(True)]
    frames = [masters[size <= 24].resize((size, size), Image.Resampling.LANCZOS)
              for size in SIZES]
    path = Path(__file__).with_name("still.ico")
    frames[-1].save(path, sizes=[frame.size for frame in frames], append_images=frames[:-1])
    with Image.open(path) as icon:
        for frame in frames:
            assert icon.ico.getimage(frame.size).tobytes() == frame.tobytes()
