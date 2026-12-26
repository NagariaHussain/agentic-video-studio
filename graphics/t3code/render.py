#!/usr/bin/env python3
"""Render t3code's Framework-style dark-mode HyperFrames slides (v1 + v2 feedback graphics)."""
from __future__ import annotations

import argparse
import shutil
import sys
from pathlib import Path

SOURCE = Path(__file__).resolve().parent
ROOT = SOURCE.parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import render_graphics as renderer

SCENES = {
    "title_t3code": (3.0, "mov"),
    "url_t3codes": (3.2, "mov"),
    "coffee": (2.8, "mp4"),
    "title_remote": (3.0, "mov"),
    # New v2 feedback graphics
    "why_cloud": (5.4, "mov"),
    "github_stars": (4.4, "mov"),
    "t3_landing_broll": (6.0, "mov"),
    "threads_projects": (26.4, "mov"),
    "oom_expand": (4.0, "mov"),
}

UI_ASSETS = {
    "github_stars": [ROOT / "work/t3code/ui_shots/github_t3code.png"],
    "t3_landing_broll": [ROOT / "work/t3code/ui_shots/t3_landing.png"],
}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("scenes", nargs="*")
    parser.add_argument("--force", action="store_true")
    args = parser.parse_args()

    renderer.WORK_DIR = ROOT / "work" / "t3code" / "ff_style"
    renderer.WORK_DIR.mkdir(parents=True, exist_ok=True)
    gfx_dir = ROOT / "work" / "t3code" / "graphics"
    gfx_dir.mkdir(parents=True, exist_ok=True)
    shell = (SOURCE / "slide.html").read_text(encoding="utf-8")
    brand = renderer.load_brand()

    targets = args.scenes or list(SCENES.keys())
    for name in targets:
        duration, fmt = SCENES[name]
        dest = gfx_dir / f"{name}.{fmt}"
        if dest.exists() and not args.force:
            print(f"[gfx] Cached {dest.name}", flush=True)
            continue
        html = renderer.WORK_DIR / f"{name}.html"
        html.write_text(shell.replace("<!-- SCENE -->", (SOURCE / f"{name}.html").read_text(encoding="utf-8")), encoding="utf-8")
        index = renderer.materialize_composition(name, "", duration, {}, brand, custom_html=str(html))
        for asset in UI_ASSETS.get(name, []):
            shutil.copy2(asset, index.parent / asset.name)
        renderer.render_hyperframe(index, dest, fps=30, fmt=fmt, quality="high")
        print(f"[gfx] Rendered {dest}", flush=True)


if __name__ == "__main__":
    main()
