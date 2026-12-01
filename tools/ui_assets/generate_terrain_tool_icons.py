#!/usr/bin/env python3
"""Generate the editor-owned terrain tool icon family.

One vector description emits editable SVG and compact runtime PNG assets for
the Terrain workspace tool shelf. The artwork is white ink so the retained
surface can tint every glyph with the semantic ink or the warm-orange active
token.

This is a development utility. The editor never invokes it at runtime.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
from pathlib import Path

from PIL import Image, ImageDraw


ROOT = Path(__file__).resolve().parents[2]
ICON_DIR = ROOT / "editor" / "assets" / "ui_icons" / "terrain"

CANVAS = 64
SCALE = 4
STROKE = 3.6
COLOR = "#F3F5F7"
RGBA = (243, 245, 247, 255)


@dataclass
class Glyph:
    """One icon drawn in the shared 64x64 design grid."""

    name: str
    svg: list[str] = field(default_factory=list)
    lines: list[list[tuple[float, float]]] = field(default_factory=list)
    width: float = STROKE
    circles: list[tuple[float, float, float]] = field(default_factory=list)
    rects: list[tuple[float, float, float, float, float]] = field(default_factory=list)
    polys: list[list[tuple[float, float]]] = field(default_factory=list)


def _scale_points(points):
    return [(round(x * SCALE), round(y * SCALE)) for x, y in points]


def stroke(glyph: Glyph, points, width=None):
    glyph.lines.append(list(points))
    if width is not None:
        glyph.width = width


def circle(glyph: Glyph, cx: float, cy: float, radius: float):
    glyph.circles.append((cx, cy, radius))


def rect(glyph: Glyph, left: float, top: float, right: float, bottom: float, radius: float = 0.0):
    glyph.rects.append((left, top, right, bottom, radius))


def polygon(glyph: Glyph, points):
    glyph.polys.append(list(points))


def select() -> Glyph:
    glyph = Glyph("select")
    polygon(glyph, [(19, 10), (48, 36), (36, 37), (43, 52), (37, 55), (30, 39), (22, 48)])
    stroke(glyph, [(19, 10), (22, 48)])
    return glyph


def raise_() -> Glyph:
    glyph = Glyph("raise")
    stroke(glyph, [(10, 50), (54, 50)])
    stroke(glyph, [(32, 46), (32, 16)])
    stroke(glyph, [(22, 26), (32, 16), (42, 26)])
    return glyph


def lower() -> Glyph:
    glyph = Glyph("lower")
    stroke(glyph, [(10, 14), (54, 14)])
    stroke(glyph, [(32, 18), (32, 48)])
    stroke(glyph, [(22, 38), (32, 48), (42, 38)])
    return glyph


def smooth() -> Glyph:
    glyph = Glyph("smooth")
    points = [
        (10.0, 40.0),
        (16.0, 26.0),
        (22.0, 26.0),
        (28.0, 40.0),
        (34.0, 40.0),
        (40.0, 26.0),
        (46.0, 26.0),
        (54.0, 40.0),
    ]
    stroke(glyph, points)
    return glyph


def flatten() -> Glyph:
    glyph = Glyph("flatten")
    stroke(glyph, [(8, 32), (56, 32)])
    stroke(glyph, [(18, 46), (46, 46)])
    stroke(glyph, [(32, 12), (32, 26)])
    stroke(glyph, [(25, 19), (32, 12), (39, 19)])
    return glyph


def noise() -> Glyph:
    glyph = Glyph("noise")
    stroke(
        glyph,
        [(8, 46), (17, 24), (25, 40), (33, 16), (41, 38), (48, 26), (56, 34)],
    )
    return glyph


def erosion() -> Glyph:
    glyph = Glyph("erosion")
    stroke(glyph, [(8, 18), (32, 46), (56, 18)])
    stroke(glyph, [(17, 18), (32, 37), (47, 18)])
    circle(glyph, 32.0, 9.0, 4.5)
    return glyph


def terrace() -> Glyph:
    glyph = Glyph("terrace")
    stroke(
        glyph,
        [
            (8, 50),
            (20, 50),
            (20, 40),
            (32, 40),
            (32, 30),
            (44, 30),
            (44, 20),
            (56, 20),
        ],
    )
    return glyph


def paint() -> Glyph:
    glyph = Glyph("paint")
    stroke(glyph, [(14, 50), (34, 30)])
    stroke(glyph, [(34, 30), (46, 18)])
    stroke(glyph, [(40, 24), (46, 30)])
    stroke(glyph, [(12, 57), (52, 57)])
    return glyph


def region() -> Glyph:
    glyph = Glyph("region")
    rect(glyph, 12.0, 16.0, 52.0, 48.0, 3.0)
    for cx, cy in ((12.0, 16.0), (52.0, 16.0), (12.0, 48.0), (52.0, 48.0)):
        rect(glyph, cx - 4.0, cy - 4.0, cx + 4.0, cy + 4.0, 1.5)
    return glyph


def measure() -> Glyph:
    glyph = Glyph("measure")
    stroke(glyph, [(10, 32), (54, 32)])
    stroke(glyph, [(10, 20), (10, 44)])
    stroke(glyph, [(54, 20), (54, 44)])
    stroke(glyph, [(18, 26), (22, 26)])
    stroke(glyph, [(30, 26), (34, 26)])
    stroke(glyph, [(42, 26), (46, 26)])
    return glyph


GLYPHS = [
    select,
    raise_,
    lower,
    smooth,
    flatten,
    noise,
    erosion,
    terrace,
    paint,
    region,
    measure,
]


def render_svg(glyph: Glyph) -> str:
    parts = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64" fill="none">'
    ]
    for points in glyph.lines:
        joined = " ".join(f"{x:g},{y:g}" for x, y in points)
        parts.append(
            f'<polyline points="{joined}" fill="none" stroke="{COLOR}" stroke-width="{glyph.width:g}" '
            'stroke-linecap="round" stroke-linejoin="round"/>'
        )
    for cx, cy, radius in glyph.circles:
        parts.append(
            f'<circle cx="{cx:g}" cy="{cy:g}" r="{radius:g}" fill="none" stroke="{COLOR}" '
            f'stroke-width="{glyph.width:g}"/>'
        )
    for left, top, right, bottom, radius in glyph.rects:
        parts.append(
            f'<rect x="{left:g}" y="{top:g}" width="{right - left:g}" height="{bottom - top:g}" '
            f'rx="{radius:g}" fill="none" stroke="{COLOR}" stroke-width="{glyph.width:g}"/>'
        )
    for points in glyph.polys:
        joined = " ".join(f"{x:g},{y:g}" for x, y in points)
        parts.append(f'<polygon points="{joined}" fill="{COLOR}"/>')
    parts.append("</svg>")
    return "".join(parts)


def render_png(glyph: Glyph) -> Image.Image:
    image = Image.new("RGBA", (CANVAS * SCALE, CANVAS * SCALE), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    width = round(glyph.width * SCALE)
    for points in glyph.lines:
        draw.line(_scale_points(points), fill=RGBA, width=width, joint="curve")
    for cx, cy, radius in glyph.circles:
        box = [
            round((cx - radius) * SCALE),
            round((cy - radius) * SCALE),
            round((cx + radius) * SCALE),
            round((cy + radius) * SCALE),
        ]
        draw.ellipse(box, outline=RGBA, width=width)
    for left, top, right, bottom, radius in glyph.rects:
        box = [
            round(left * SCALE),
            round(top * SCALE),
            round(right * SCALE),
            round(bottom * SCALE),
        ]
        draw.rounded_rectangle(
            box, radius=round(radius * SCALE), outline=RGBA, width=width
        )
    for points in glyph.polys:
        draw.polygon(_scale_points(points), fill=RGBA)
    return image.resize((CANVAS, CANVAS), Image.Resampling.LANCZOS)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--out",
        type=Path,
        default=ICON_DIR,
        help="Output directory for the generated terrain tool icons.",
    )
    args = parser.parse_args()
    out_dir: Path = args.out
    out_dir.mkdir(parents=True, exist_ok=True)
    for builder in GLYPHS:
        glyph = builder()
        (out_dir / f"{glyph.name}.svg").write_text(
            render_svg(glyph), encoding="utf-8"
        )
        render_png(glyph).save(out_dir / f"{glyph.name}.png")
        print(f"terrain tool icon: {glyph.name}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
