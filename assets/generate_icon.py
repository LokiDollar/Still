"""Run with Pillow and resvg-py to regenerate Cue from the original SVG."""
from io import BytesIO
from pathlib import Path

from PIL import Image
from resvg_py import svg_to_bytes

SIZES = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)
ASSETS = Path(__file__).parent


if __name__ == "__main__":
    data = svg_to_bytes(svg_path=str(ASSETS / "still.svg"), width=1024, height=1024)
    master = Image.open(BytesIO(data)).convert("RGBA")
    frames = [master.resize((n, n), Image.Resampling.LANCZOS) for n in SIZES]
    frames[-1].save(ASSETS / "still.png")
    path = ASSETS / "still.ico"
    frames[-1].save(path, sizes=[frame.size for frame in frames], append_images=frames[:-1])
    with Image.open(path) as icon:
        for frame in frames:
            assert icon.ico.getimage(frame.size).tobytes() == frame.tobytes()
