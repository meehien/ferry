#!/usr/bin/env python3
"""Writes crates/shellship-model/src/ui/icons.rs: the icons of names.txt, from the Lucide set
and from the folder own.

  curl -L https://registry.npmjs.org/lucide-static/-/lucide-static-1.96.0.tgz | tar xz
  scripts/icons/make-icons.py package
"""
import json
import pathlib
import re
import sys
import xml.etree.ElementTree as ET

here = pathlib.Path(__file__).resolve().parent
package = pathlib.Path(sys.argv[1])
version = json.loads((package / "package.json").read_text())["version"]


def n(v):
    return f"{v:.3f}".rstrip("0").rstrip(".")


def path(kind, a):
    f = lambda k, d=0.0: float(a.get(k, d))
    if kind == "path":
        # A relative start would count from the end of the path before it.
        # "16.36.8" are two numbers.
        number = r"(-?(?:\d+\.?\d*|\.\d+))"
        start = re.match(rf"m\s*{number}[\s,]*{number}\s*(.*)", a["d"], re.S)
        if not start:
            return a["d"]
        x, y, rest = start.groups()
        return f"M{x} {y}{'l' if rest[:1] in '-.0123456789' and rest else ''}{rest}"
    if kind == "line":
        return f"M{n(f('x1'))} {n(f('y1'))}L{n(f('x2'))} {n(f('y2'))}"
    if kind in ("polyline", "polygon"):
        p = a["points"].replace(",", " ").split()
        return "M" + "L".join(" ".join(p[i:i + 2]) for i in range(0, len(p), 2)) + ("z" if kind == "polygon" else "")
    if kind in ("circle", "ellipse"):
        x, y, rx, ry = f("cx"), f("cy"), f("rx", a.get("r", 0)), f("ry", a.get("r", 0))
        return f"M{n(x - rx)} {n(y)}a{n(rx)} {n(ry)} 0 1 0 {n(2 * rx)} 0a{n(rx)} {n(ry)} 0 1 0 {n(-2 * rx)} 0z"
    if kind == "rect":
        x, y, w, h, r = f("x"), f("y"), f("width"), f("height"), f("rx")
        if not r:
            return f"M{n(x)} {n(y)}h{n(w)}v{n(h)}h{n(-w)}z"
        c = lambda dx, dy: f"a{n(r)} {n(r)} 0 0 1 {n(dx)} {n(dy)}"
        return f"M{n(x + r)} {n(y)}h{n(w - 2 * r)}{c(r, r)}v{n(h - 2 * r)}{c(-r, r)}h{n(2 * r - w)}{c(-r, -r)}v{n(2 * r - h)}{c(r, -r)}z"
    raise SystemExit(f"unknown element {kind}")


def elements(name):
    svg = ET.parse((here if name.startswith("own/") else package / "icons") / f"{name}.svg").getroot()
    return [(e.tag.rsplit("}", 1)[-1], e.attrib) for e in svg]


rows = []
for line in (here / "names.txt").read_text().splitlines():
    if line and not line.startswith("#"):
        ours, theirs = line.split()
        rows.append(f'    ("{ours}", "{"".join(path(k, a) for k, a in elements(theirs))}"),')

text = (here / "icons.rs.in").read_text().replace("@VERSION@", version).replace("@ROWS@", "\n".join(rows))
(here.parent.parent / "crates/shellship-model/src/ui/icons.rs").write_text(text)
