#!/usr/bin/env python3
"""Render HyperFrames compositions (intro, explainer inserts, alpha lower-thirds/overlays) from work/edl.json."""

from __future__ import annotations

import argparse
import json
import shutil
from pathlib import Path
from typing import Any

from common import (
    GRAPHICS_DIR,
    ROOT_DIR,
    WORK_DIR,
    ensure_dirs,
    ensure_hyperframes_env,
    ffprobe_info,
    load_brand,
    load_json,
    run_cmd,
    save_json,
)


def materialize_composition(
    comp_id: str,
    template_name: str,
    duration: float,
    props: dict[str, Any],
    brand: dict[str, Any],
    custom_html: str | None = None,
) -> Path:
    """Create a self-contained HyperFrames HTML folder under work/graphics/<comp_id>/."""
    comp_dir = WORK_DIR / "graphics" / comp_id
    comp_dir.mkdir(parents=True, exist_ok=True)

    # Copy local vendored GSAP + official Frappe UI tokens & InterVar fonts for 100% offline deterministic renders
    gsap_src = GRAPHICS_DIR / "vendor" / "gsap.min.js"
    if gsap_src.exists():
        shutil.copy2(gsap_src, comp_dir / "gsap.min.js")
    tokens_css = GRAPHICS_DIR / "vendor" / "frappe-tokens.css"
    if tokens_css.exists():
        shutil.copy2(tokens_css, comp_dir / "frappe-tokens.css")
    fonts_src = GRAPHICS_DIR / "vendor" / "fonts"
    if fonts_src.exists():
        shutil.copytree(fonts_src, comp_dir / "fonts", dirs_exist_ok=True)

    if custom_html:
        src_html = Path(custom_html)
        if not src_html.is_absolute():
            src_html = ROOT_DIR / src_html
        html = src_html.read_text(encoding="utf-8")
    else:
        tpl_path = GRAPHICS_DIR / template_name / "index.html"
        if not tpl_path.exists():
            raise FileNotFoundError(f"HyperFrames template not found: {tpl_path}")
        html = tpl_path.read_text(encoding="utf-8")

    payload = {
        "duration": round(float(duration), 3),
        "brand": brand,
        "props": props,
    }
    html = html.replace("__DURATION__", f"{float(duration):.3f}")
    html = html.replace("__WIDTH__", str(brand["canvas"]["width"]))
    html = html.replace("__HEIGHT__", str(brand["canvas"]["height"]))
    html = html.replace("__PROPS_JSON__", json.dumps(payload, ensure_ascii=False))

    out_html = comp_dir / "index.html"
    out_html.write_text(html, encoding="utf-8")

    # Minimal hyperframes.json for project-local commands
    hf_cfg = comp_dir / "hyperframes.json"
    if not hf_cfg.exists():
        save_json(
            hf_cfg,
            {
                "$schema": "https://hyperframes.heygen.com/schema/hyperframes.json",
                "paths": {"blocks": "compositions", "components": "components", "assets": "assets"},
            },
        )
    return out_html


def render_hyperframe(
    html_path: Path,
    out_path: Path,
    *,
    fps: int,
    fmt: str,
    quality: str,
    skip_check: bool = False,
) -> dict[str, Any]:
    env = ensure_hyperframes_env()
    hf_bin = str(ROOT_DIR / "node_modules" / ".bin" / "hyperframes")
    comp_dir = html_path.parent

    if not skip_check:
        proc = run_cmd([hf_bin, "lint", str(comp_dir)], env=env, check=False)
        if proc.returncode != 0:
            print(f"[graphics] Warning: hyperframes lint reported notes on {comp_dir.name}:\n{proc.stdout[-500:]}")

    cmd = [
        hf_bin,
        "render",
        str(comp_dir),
        "--format",
        fmt,
        "--fps",
        str(fps),
        "--quality",
        quality,
        "--workers",
        "2",
        "--output",
        str(out_path),
    ]
    print(f"[graphics] Rendering {comp_dir.name} ({fmt}, {fps}fps, {quality}) -> {out_path.name}")
    run_cmd(cmd, env=env)
    info = ffprobe_info(out_path)
    return {
        "id": comp_dir.name,
        "html": str(html_path.resolve()),
        "path": str(out_path.resolve()),
        "format": fmt,
        "duration": info["duration"],
        "width": info["width"],
        "height": info["height"],
    }


def main() -> None:
    parser = argparse.ArgumentParser(description="Render all HyperFrames graphics specified in work/edl.json")
    parser.add_argument("--edl", default=str(WORK_DIR / "edl.json"))
    parser.add_argument("--quality", default="looks", choices=["draft", "looks", "delivery", "standard", "high"])
    parser.add_argument("--also-prores", action="store_true", help="Also render ProRes 4444 .mov for NLE alpha import")
    parser.add_argument("--force", action="store_true", help="Re-render even if output already exists")
    args = parser.parse_args()

    ensure_dirs()
    brand = load_brand()
    edl = load_json(Path(args.edl))
    fps = int(brand["canvas"]["fps"])
    rendered: dict[str, Any] = {}

    # 1. Intro (full-screen MP4)
    intro = edl.get("intro")
    if intro:
        cid = "intro"
        html = materialize_composition(
            cid,
            intro.get("template", "intro"),
            float(intro.get("duration", 4.0)),
            intro.get("props", {}),
            brand,
            custom_html=intro.get("html_path"),
        )
        out_mp4 = WORK_DIR / "graphics" / f"{cid}.mp4"
        if args.force or not out_mp4.exists():
            rendered[cid] = render_hyperframe(html, out_mp4, fps=fps, fmt="mp4", quality=args.quality)
        else:
            info = ffprobe_info(out_mp4)
            rendered[cid] = {"id": cid, "html": str(html), "path": str(out_mp4.resolve()), "format": "mp4", "duration": info["duration"]}

    # 2. Full-screen Explainer Inserts (between cuts)
    for idx, ins in enumerate(edl.get("inserts", [])):
        cid = ins.get("id") or f"insert_{idx+1:02d}"
        html = materialize_composition(
            cid,
            ins.get("template", "explainer"),
            float(ins.get("duration", 4.5)),
            ins.get("props", {}),
            brand,
            custom_html=ins.get("html_path"),
        )
        out_mp4 = WORK_DIR / "graphics" / f"{cid}.mp4"
        if args.force or not out_mp4.exists():
            rendered[cid] = render_hyperframe(html, out_mp4, fps=fps, fmt="mp4", quality=args.quality)
        else:
            info = ffprobe_info(out_mp4)
            rendered[cid] = {"id": cid, "html": str(html), "path": str(out_mp4.resolve()), "format": "mp4", "duration": info["duration"]}

    # 3. Transparent Alpha Overlays (lower-thirds, callouts on top of footage)
    for idx, ov in enumerate(edl.get("overlays", [])):
        cid = ov.get("id") or f"overlay_{idx+1:02d}"
        is_alpha = bool(ov.get("alpha", True))
        fmt = "webm" if is_alpha else "mp4"
        ext = "webm" if is_alpha else "mp4"
        html = materialize_composition(
            cid,
            ov.get("template", "lower-third"),
            float(ov.get("duration", 4.0)),
            ov.get("props", {}),
            brand,
            custom_html=ov.get("html_path"),
        )
        out_file = WORK_DIR / "graphics" / f"{cid}.{ext}"
        if args.force or not out_file.exists():
            meta = render_hyperframe(html, out_file, fps=fps, fmt=fmt, quality=args.quality)
        else:
            info = ffprobe_info(out_file)
            meta = {"id": cid, "html": str(html), "path": str(out_file.resolve()), "format": fmt, "duration": info["duration"]}

        if is_alpha and args.also_prores:
            prores_out = WORK_DIR / "graphics" / f"{cid}_prores4444.mov"
            if args.force or not prores_out.exists():
                render_hyperframe(html, prores_out, fps=fps, fmt="mov", quality=args.quality)
            meta["prores_path"] = str(prores_out.resolve())

        meta["alpha"] = is_alpha
        rendered[cid] = meta

    manifest_path = WORK_DIR / "graphics_manifest.json"
    save_json(manifest_path, rendered)
    print(f"[graphics] Rendered {len(rendered)} HyperFrames asset(s) -> {manifest_path}")


if __name__ == "__main__":
    main()
