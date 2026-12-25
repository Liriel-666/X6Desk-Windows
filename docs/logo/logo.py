"""X5Desk's wordmark as SVG: "X", a small sphere for the o, "Desk", the letters as outlines of the app's own Inter.

The sphere: a circle on the o's place (its height and overshoot), the equator as a solid ellipse, a meridian dashed.
Usage: python3 logo.py  (in docs/logo; needs fontTools). Writes logo-light.svg (dark ink) and logo-dark.svg.
"""
import math, pathlib, sys

from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

HERE = pathlib.Path(__file__).resolve().parent
FONT = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "../../crates/app/fonts/InterVariable.ttf"
WEIGHT, GROW, OUTER, INNER = 600, 1.16, 0.1, 0.05  # the sphere: size against the o, strokes against its diameter
TILT, TURN = 0.38, 0.42  # half axes of the equator and the meridian against the radius

font = instantiateVariableFont(TTFont(FONT), {"wght": WEIGHT, "opsz": 32})
glyphs, cmap, adv = font.getGlyphSet(), font.getBestCmap(), font["hmtx"]


def bounds(c):
    p = BoundsPen(glyphs)
    glyphs[cmap[ord(c)]].draw(p)
    return p.bounds


def arc(cx, cy, rx, ry, a, b):
    """The ellipse's arc from angle a to b (degrees, clockwise on screen) as a path."""
    p = [(cx + rx * math.cos(math.radians(t)), cy + ry * math.sin(math.radians(t))) for t in (a, b)]
    return f"M{p[0][0]:.1f} {p[0][1]:.1f}A{rx:.1f} {ry:.1f} 0 {int(b - a > 180)} 1 {p[1][0]:.1f} {p[1][1]:.1f}"


x, letters = 0, []
top = bounds("D")[3]
for c in "X5Desk":
    if c == "o":
        x0, y0, x1, y1 = bounds("o")
        d = (y1 - y0) * GROW
        side = x0  # the o's own side bearing
        cx, cy, r = x + side + d / 2, top - (y0 + y1) / 2 - (d - (y1 - y0)) / 2, d / 2
        x += 2 * side + d
        continue
    pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.0f}")
    glyphs[cmap[ord(c)]].draw(TransformPen(pen, (1, 0, 0, -1, x, top)))
    letters.append(pen.getCommands())
    x += adv[cmap[ord(c)]][0]

so, si = d * OUTER, d * INNER
ro = r - so / 2
# the meridian, three dashes on each side: above, between and below the equator's two lines, clear of them
ry, rx = ro, ro * TURN
dashes = []
for side in (-90, 90):
    for a, b in ((35, 58), (81, 99), (122, 145)):
        dashes.append(arc(cx, cy, rx, ry, side + a, side + b))
pad = 60
box = f"{-pad} {-pad} {x + 2 * pad:.0f} {top + bounds('s')[1] * -1 + 2 * pad:.0f}"
for name, ink in (("light", "#16181d"), ("dark", "#f2f4f8")):
    (HERE / f"logo-{name}.svg").write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{box}" role="img" aria-label="X5Desk"><title>X5Desk</title>\n'
        f'<path fill="{ink}" d="{"".join(letters)}"/>\n'
        f'<g fill="none" stroke="{ink}" stroke-linecap="round">\n'
        f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{ro:.1f}" stroke-width="{so:.1f}"/>\n'
        f'<g stroke-width="{si:.1f}"><ellipse cx="{cx:.1f}" cy="{cy:.1f}" rx="{ro:.1f}" ry="{ro * TILT:.1f}"/>\n'
        f'<path d="{"".join(dashes)}"/></g>\n</g></svg>\n')
