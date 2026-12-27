#!/usr/bin/env python3
"""Frame the README and social preview from the Horizon plate and film lockup.

    python3 art/art.py /path/to/horizon-plate.png /path/to/ferroflate-study-pulse.mp4

Requires Pillow and ffmpeg. The 4K plate and 1080p film are not part of the crate.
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
    image = Image.open(BytesIO(frame)).convert("RGB").point(lambda v: min(255, round(v * 255 / 251)))
    return image.crop(image.convert("L").point(lambda v: 255 if v < 186 else 0).getbbox())


def render(field, mark, size, tip, width):
    # Crop rather than squeezing the oil to fit a shorter canvas. Frame each
    # format from the tallest peak so the air above it is independent of zoom.
    scale = field.width / size[0]
    first = field.convert("L").point(lambda v: 255 if v < 192 else 0).getbbox()[1]
    top = round(first - tip * scale)
    bottom = top + round(size[1] * scale)
    if top < 0 or bottom > field.height:
        raise ValueError("The selected frame does not cover the Horizon crop")
    card = field.crop((0, top, field.width, bottom)).resize(size, Image.Resampling.LANCZOS)
    height = round(width * mark.height / mark.width)
    logo = mark.resize((width, height), Image.Resampling.LANCZOS)
    card.paste(logo, ((size[0] - width) // 2, (tip - height) // 2))
    return card


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    peaks = Image.open(sys.argv[1]).convert("RGB")
    mark = wordmark(sys.argv[2])
    render(peaks, mark, (1920, 720), 312, 696).save(OUT / "ferroflate.png", optimize=True)
    render(peaks, mark, (1280, 640), 284, 544).save(OUT / "social.png", optimize=True)


if __name__ == "__main__":
    main()
