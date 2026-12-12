"""Compare RGB screenshot regions without resizing, alignment or file writes."""

from pathlib import Path

import numpy as np
from PIL import Image


TILE_SIZE = 32
MAE_LIMIT = 3.0
OVER20_LIMIT = 0.01
TILE_MAE_LIMIT = 8.0


def _read_rgb(path):
    with Image.open(Path(path)) as image:
        if getattr(image, "n_frames", 1) != 1:
            raise ValueError(f"Expected a single screenshot in {path}")
        return np.asarray(image.convert("RGB"))


def _region_metrics(delta, left, top):
    """Measure every full tile, including tiles straddling a grid boundary."""
    height, width, channels = delta.shape
    h, w = min(TILE_SIZE, height), min(TILE_SIZE, width)
    over20 = int(np.count_nonzero((delta > 20).any(axis=2))) / (height * width)

    # Exact summed areas avoid rounding near the limits. A partial-width
    # or partial-height tile is used only if the whole region is smaller.
    integral = np.zeros((height + 1, width + 1), dtype=np.int64)
    values = integral[1:, 1:]
    delta.sum(axis=2, out=values)
    values.cumsum(axis=0, out=values)
    values.cumsum(axis=1, out=values)
    mae = int(integral[-1, -1]) / int(delta.size)
    totals = integral[h:, w:] - integral[:-h, w:]
    totals -= integral[h:, :-w]
    totals += integral[:-h, :-w]
    # argmax picks the topmost, then leftmost tile in a tie.
    y, x = divmod(int(totals.argmax()), totals.shape[1])
    worst = int(totals[y, x]) / (w * h * channels)
    x += left
    y += top
    return {
        "mae": mae,
        "over20": over20,
        "worst_tile_mae": worst,
        "worst_tile": [x, y, x + w, y + h],
        "flagged": mae > MAE_LIMIT or over20 > OVER20_LIMIT or worst > TILE_MAE_LIMIT,
    }


def compare(ref_path, rust_path, regions: dict[str, tuple[int, int, int, int]]) -> dict[str, dict]:
    """Measure each named (left, top, right, bottom) box in screenshot coordinates.

    Right and bottom edges are exclusive, including in returned worst_tile
    boxes. Errors are in 8-bit RGB units. over20 counts each pixel at most
    once. Missing or undecodable images raise OSError. Invalid regions and
    incompatible screenshot sizes raise ValueError.
    """
    if not isinstance(regions, dict) or not regions:
        raise ValueError("Provide at least one named screenshot region")
    ref = _read_rgb(ref_path)
    rust = _read_rgb(rust_path)
    if ref.shape != rust.shape:
        raise ValueError(f"Screenshot sizes differ: {ref.shape[1]}x{ref.shape[0]} vs {rust.shape[1]}x{rust.shape[0]}")
    height, width = ref.shape[:2]
    results = {}
    for name, box in regions.items():
        if not isinstance(name, str) or not name.strip():
            raise ValueError("Each region needs a nonempty name")
        if not isinstance(box, (tuple, list)) or len(box) != 4 or any(type(v) is not int for v in box):
            raise ValueError(f"Region {name!r} needs four integer coordinates")
        left, top, right, bottom = box
        if not (0 <= left < right <= width and 0 <= top < bottom <= height):
            raise ValueError(f"Region {name!r} {box} is empty or outside {width}x{height}")
        area = np.s_[top:bottom, left:right]
        delta = np.subtract(ref[area], rust[area], dtype=np.int16)
        np.abs(delta, out=delta)
        results[name] = _region_metrics(delta, left, top)
    return results
