#!/usr/bin/env python3
"""Render the README banner, chart header and GitHub social preview from the launch film masters.

    python3 art/art.py /path/to/ferroflate-study-pulse-0552.png /path/to/ferroflate-study-pulse.mp4

Requires Pillow and ffmpeg. The 1080p inputs are not part of the crate.
"""
from io import BytesIO
from pathlib import Path
import subprocess
import sys

from PIL import Image


OUT = Path(__file__).parent


def wordmark(movie):
    # The droplets have joined the letters, just before the light sweeps over the mark.
    frame = subprocess.check_output([
        "ffmpeg", "-v", "error", "-ss", "27.933333", "-i", movie, "-frames:v", "1",
        "-vf", "crop=1640:300:134:390", "-f", "image2pipe", "-vcodec", "png", "-",
    ])
    # Restore the white of the paper after video compression.
    return Image.open(BytesIO(frame)).point(lambda v: min(255, round(v * 255 / 251)))


def render(name, size, field, horizon, mark, width):
    card = Image.new("RGB", size, "white")
    # Frame the peaks more tightly in the short README header than in the 2:1 card.
    waves = field.resize((card.width, card.height - horizon), Image.Resampling.LANCZOS)
    card.paste(waves, (0, horizon))
    height = round(width * mark.height / mark.width)
    logo = mark.resize((width, height), Image.Resampling.LANCZOS)
    card.paste(logo, ((card.width - width) // 2, (horizon - height) // 2))
    card.save(OUT / name, optimize=True)


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    peaks = Image.open(sys.argv[1]).convert("RGB")
    mark = wordmark(sys.argv[2])
    render("ferroflate.png", (1920, 680), peaks.crop((0, 280, 1920, 840)), 268, mark, 1080)
    render("social.png", (1280, 640), peaks.crop((0, 280, 1920, 895)), 230, mark, 890)

    # A compact monochrome strip for embedding in the standalone benchmark SVGs.
    strip = peaks.crop((0, 220, 1920, 860)).convert("L").resize((648, 216), Image.Resampling.LANCZOS)
    fade = Image.new("L", strip.size, 255)
    fade.paste(Image.linear_gradient("L").rotate(90).resize((224, strip.height)), (0, 0))
    Image.composite(strip, Image.new("L", strip.size, 255), fade).save(
        OUT / "peaks.jpg", quality=95, optimize=True)


if __name__ == "__main__":
    main()
