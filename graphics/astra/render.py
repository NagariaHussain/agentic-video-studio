"""Render Astra's three Framework-style slides with local HyperFrames assets."""
import argparse
import sys
from pathlib import Path

SOURCE = Path(__file__).resolve().parent
ROOT = SOURCE.parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import render_graphics as renderer

SCENES = {"variants": (16.6, "mov"), "coffee": (2.8, "mp4"), "sketch": (3.8, "mov")}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scenes", nargs="*", help="variants, coffee, sketch (default all)")
    parser.add_argument("--prepare-only", action="store_true")
    args = parser.parse_args()
    renderer.WORK_DIR = ROOT / "work/astra/ff_style"
    renderer.WORK_DIR.mkdir(parents=True, exist_ok=True)
    shell = (SOURCE / "slide.html").read_text()
    for name in args.scenes or SCENES:
        if name not in SCENES:
            parser.error(f"Unknown slide {name}")
        duration, fmt = SCENES[name]
        html = renderer.WORK_DIR / f"{name}.html"
        html.write_text(shell.replace("<!-- SCENE -->", (SOURCE / f"{name}.html").read_text()))
        index = renderer.materialize_composition(
            name, "", duration, {}, renderer.load_brand(), custom_html=str(html)
        )
        if not args.prepare_only:
            dest = renderer.WORK_DIR / "graphics" / f"{name}.{fmt}"
            renderer.render_hyperframe(index, dest, fps=30, fmt=fmt, quality="high")


if __name__ == "__main__":
    main()
