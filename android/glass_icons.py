#!/usr/bin/env python3
"""Writes the launcher's glass icons (crates/horizon-theme/icons/glass/*.svg) as Android drawables,
glass_<name>.xml, into the folder given. android/build.sh runs it, so there is one set of icons."""
import pathlib
import re
import sys
import xml.etree.ElementTree as ET

SVG = "{http://www.w3.org/2000/svg}"


NUMBER = re.compile(r"[\s,]*([+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)")
FLAG = re.compile(r"[\s,]*([01])")


def arcs_apart(data):
    """Puts spaces around arcs' flags: SVG lets them run into the next number, Android doesn't."""

    def apart(arc):
        numbers, at, out = arc[2], 0, []
        while numbers[at:].strip(" ,\n\t"):
            found = (FLAG if len(out) % 7 in (3, 4) else NUMBER).match(numbers, at)
            if not found:
                raise SystemExit(f"bad arc {arc[0]!r}")
            out.append(found[1])
            at = found.end()
        return arc[1] + " ".join(out)

    return re.sub(r"([aA])([^a-df-zA-DF-Z]*)", apart, data)


def path(shape, filled):
    if shape.tag == SVG + "path":
        data = arcs_apart(shape.get("d"))
    elif shape.tag == SVG + "circle":
        x, y, r = (float(shape.get(k)) for k in ("cx", "cy", "r"))
        data = f"M{x - r},{y}a{r},{r} 0 1,0 {2 * r},0a{r},{r} 0 1,0 {-2 * r},0z"
    else:
        raise SystemExit(f"unknown shape {shape.tag}")
    paint = 'android:fillColor="#fff"'
    if not filled:
        paint = (
            'android:strokeColor="#fff" '
            f'android:strokeWidth="{shape.get("stroke-width", "1.5")}" '
            f'android:strokeLineCap="{shape.get("stroke-linecap", "butt")}" '
            f'android:strokeLineJoin="{shape.get("stroke-linejoin", "miter")}"'
        )
    return f'<path android:pathData="{data}" {paint}/>'


def main():
    out = pathlib.Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    icons = pathlib.Path(__file__).parent.parent / "crates/horizon-theme/icons/glass"
    for svg in sorted(icons.glob("*.svg")):
        root = ET.parse(svg).getroot()
        if root.find(SVG + "mask") is not None:
            continue  # Android's drawables have no masks; the app draws none of these.
        width, height = root.get("viewBox").split()[2:]
        shapes = "".join(path(shape, root.get("fill") != "none") for shape in root)
        name = "glass_" + svg.stem.replace("-", "_")
        (out / f"{name}.xml").write_text(
            '<vector xmlns:android="http://schemas.android.com/apk/res/android" '
            f'android:width="24dp" android:height="24dp" android:viewportWidth="{width}" '
            f'android:viewportHeight="{height}">{shapes}</vector>\n'
        )


main()
