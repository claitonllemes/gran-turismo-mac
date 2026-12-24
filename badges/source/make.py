#!/usr/bin/env python3
"""make.py [id...]: draws the badges (all of them when no id is given) into ../earned and ../not-earned, as SVG and PNG.

Needs only what comes with Xcode's command line tools. The level of each badge is read from the achievements' catalogue."""
import math, pathlib, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = pathlib.Path(__file__).resolve().parent
OUT = HERE.parent
CATALOGUE = OUT.parent / "gt4/achievements/catalogue.txt"
PNG_WIDTH = 256
METAL = {"bronze": ("#F6C39A", "#B87243"), "silver": ("#F2F4F7", "#A9B0BA")}  # top and bottom of the drawing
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


def svg(path, metal):
    """One badge; metal is None for the look of one not earned yet."""
    shape = squircle(122)
    fill, defs = GRAY, ""
    if metal:
        fill = "url(#m)"
        defs = (f'<linearGradient id="m" gradientUnits="userSpaceOnUse" x1="0" y1="30" x2="0" y2="226"><stop offset="0" stop-color="{metal[0]}"/>'
                f'<stop offset="1" stop-color="{metal[1]}"/></linearGradient>')
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256"><defs>{defs}<clipPath id="c"><path d="{shape}"/></clipPath></defs>'
            f'<path d="{shape}" fill="{"#000" if metal else GRAY_BACK}"/><path clip-path="url(#c)" fill="{fill}" fill-rule="evenodd" d="{path}"/></svg>\n')


def main():
    level = dict(re.findall(r"^\[([\w-]+)\]$.*?^level = (\w+)$", CATALOGUE.read_text(), re.M | re.S))
    drawn = re.findall(r'^    \{"([\w-]+)", \{', (HERE / "looks.hpp").read_text(), re.M)
    ids = sys.argv[1:] or drawn
    if wrong := [i for i in ids if i not in drawn or i not in level]:
        sys.exit(f"not in looks.hpp or not in the catalogue: {', '.join(wrong)}")
    with tempfile.TemporaryDirectory() as tmp:
        stencil, render = f"{tmp}/stencil", f"{tmp}/render"
        subprocess.run(["clang++", "-std=c++20", "-O2", str(HERE / "stencil.cpp"), "-o", stencil], check=True)
        subprocess.run(["swiftc", "-O", str(HERE / "render.swift"), "-o", render], check=True)
        with ThreadPoolExecutor(2) as pool:  # each stencil already uses eight threads
            paths = pool.map(lambda i: subprocess.run([stencil, i], check=True, capture_output=True, text=True).stdout.strip(), ids)
            jobs = []
            for i, path in zip(ids, paths):
                for folder, metal in (("earned", METAL[level[i]]), ("not-earned", None)):
                    file = OUT / folder / f"{i}.svg"
                    file.parent.mkdir(exist_ok=True)
                    file.write_text(svg(path, metal))
                    jobs += [str(file), str(file.with_suffix(".png"))]
        subprocess.run([render, str(PNG_WIDTH), *jobs], check=True)
    print(f"{len(ids)} badges")


if __name__ == "__main__":
    main()
