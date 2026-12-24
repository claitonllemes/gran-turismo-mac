#!/usr/bin/env python3
"""make.py [id...]: draws the badges (all of them when no id is given) into ../earned and ../not-earned, as SVG.

Needs only clang++. The level of each badge is read from the achievements' catalogue."""
import math, pathlib, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = pathlib.Path(__file__).resolve().parent
OUT = HERE.parent
CATALOGUE = OUT.parent / "gt4/achievements/catalogue.txt"
METAL = {"bronze": ("#F6C39A", "#B87243"), "silver": ("#F2F4F7", "#A9B0BA"), "gold": ("#FBE9A8", "#D1A53A")}  # top and bottom of the drawing
# Legendary: one sheet of holographic foil over the whole drawing, from the top left to the bottom right, creased by two white glints.
FOIL = [(0, "#EBDDFF"), (.10, "#C4A8FF"), (.21, "#86B6FF"), (.30, "#7FEAF0"), (.30, "#FFFFFF"), (.345, "#FFFFFF"), (.345, "#94F2D2"), (.44, "#DDFDB6"),
        (.53, "#FFEC9A"), (.62, "#FFBBA8"), (.62, "#FFFFFF"), (.645, "#FFFFFF"), (.645, "#FFA3D6"), (.76, "#CE9BFF"), (.88, "#86AEFF"), (1, "#82E8F0")]
GRAY, GRAY_BACK = "#A9A9A9", "#EDEDED"  # not earned yet


def squircle(half, n=4.6, seg=64):
    """The outline: a superellipse centred on the 256 x 256 canvas."""
    pts = []
    for i in range(seg):
        t = 2 * math.pi * i / seg
        c, s = math.cos(t), math.sin(t)
        r = half / (abs(c) ** n + abs(s) ** n) ** (1 / n)
        x, y = r * c, r * s
        nx, ny = math.copysign(abs(x / half) ** (n - 1), x), math.copysign(abs(y / half) ** (n - 1), y)
        l = math.hypot(nx, ny)
        pts.append((128 + x, 128 + y, -ny / l, nx / l))
    d = f"M{pts[0][0]:.2f} {pts[0][1]:.2f}"
    for a, b in zip(pts, pts[1:] + pts[:1]):
        h = math.hypot(b[0] - a[0], b[1] - a[1]) / 3
        d += f"C{a[0] + a[2] * h:.2f} {a[1] + a[3] * h:.2f} {b[0] - b[2] * h:.2f} {b[1] - b[3] * h:.2f} {b[0]:.2f} {b[1]:.2f}"
    return d + "z"


def svg(path, level):
    """One badge; level is None for the look of one not earned yet."""
    shape = squircle(122)
    fill, defs = GRAY, ""
    if level:
        fill = "url(#m)"
        line, stops = 'x1="0" y1="30" x2="0" y2="226"', FOIL
        if level == "legendary":
            line = 'x1="44" y1="22" x2="212" y2="234"'
        else:
            stops = zip((0, 1), METAL[level])
        defs = (f'<linearGradient id="m" gradientUnits="userSpaceOnUse" {line}>'
                + "".join(f'<stop offset="{at:g}" stop-color="{color}"/>' for at, color in stops) + "</linearGradient>")
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256"><defs>{defs}<clipPath id="c"><path d="{shape}"/></clipPath></defs>'
            f'<path d="{shape}" fill="{"#000" if level else GRAY_BACK}"/><path clip-path="url(#c)" fill="{fill}" fill-rule="evenodd" d="{path}"/></svg>\n')


def main():
    level = dict(re.findall(r"^\[([\w-]+)\]$.*?^level = (\w+)$", CATALOGUE.read_text(), re.M | re.S))
    drawn = re.findall(r'^    \{"([\w-]+)", \{', (HERE / "looks.hpp").read_text(), re.M)
    ids = sys.argv[1:] or drawn
    if wrong := [i for i in ids if i not in drawn or i not in level]:
        sys.exit(f"not in looks.hpp or not in the catalogue: {', '.join(wrong)}")
    with tempfile.TemporaryDirectory() as tmp:
        stencil = f"{tmp}/stencil"
        subprocess.run(["clang++", "-std=c++20", "-O2", str(HERE / "stencil.cpp"), "-o", stencil], check=True)
        with ThreadPoolExecutor(2) as pool:  # each stencil already uses eight threads
            paths = pool.map(lambda i: subprocess.run([stencil, i], check=True, capture_output=True, text=True).stdout.strip(), ids)
            for i, path in zip(ids, paths):
                for folder, finish in (("earned", level[i]), ("not-earned", None)):
                    file = OUT / folder / f"{i}.svg"
                    file.parent.mkdir(exist_ok=True)
                    file.write_text(svg(path, finish))
    print(f"{len(ids)} badges")


if __name__ == "__main__":
    main()
