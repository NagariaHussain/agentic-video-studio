#!/usr/bin/env python3
"""Hybrid Thumbnail Pipeline:
1. Extracts & ranks sharpest talking-head frames from raw camera footage (Laplacian sharpness).
2. Saves a labeled 6-frame contact sheet (`work/thumbs/candidates_sheet.png`).
3. Renders a clean 1280x720 thumbnail (`output/thumbnail.png`) via HyperFrames HTML compositor
   using the real extracted face frame + optional screen still + bold typography.
4. Generates a Mobile Safe-Zone & 200px Smartphone Readability QA sheet (`output/thumbnail_qa.png`).
"""

from __future__ import annotations

import argparse
import base64
import json
import shutil
from pathlib import Path
from typing import Any

import numpy as np
from PIL import Image, ImageDraw

from common import (
    GRAPHICS_DIR,
    OUTPUT_DIR,
    ROOT_DIR,
    WORK_DIR,
    ensure_dirs,
    ensure_hyperframes_env,
    load_brand,
    load_json,
    run_cmd,
    save_json,
)


def laplacian_sharpness(img: Image.Image) -> float:
    gray = np.asarray(img.convert("L"), dtype=np.float32)
    lap = (
        -4.0 * gray[1:-1, 1:-1]
        + gray[:-2, 1:-1]
        + gray[2:, 1:-1]
        + gray[1:-1, :-2]
        + gray[1:-1, 2:]
    )
    return float(lap.var())


def extract_frame(video_path: Path, ts: float, out_png: Path) -> bool:
    proc = run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            f"{max(0.0, ts):.3f}",
            "-i",
            str(video_path),
            "-frames:v",
            "1",
            str(out_png),
        ],
        check=False,
    )
    return proc.returncode == 0 and out_png.exists()


def extract_top_candidates(video_path: Path, duration: float, count: int = 6) -> list[dict[str, Any]]:
    thumb_dir = WORK_DIR / "thumbs"
    thumb_dir.mkdir(parents=True, exist_ok=True)

    # Sample 18 evenly spaced frames across 8%..92% of the video, pick sharpest spaced winners
    n_probes = min(18, max(count, int(duration)))
    scored: list[dict[str, Any]] = []
    for i in range(n_probes):
        frac = 0.08 + 0.84 * (i / max(1, n_probes - 1))
        ts = round(duration * frac, 2)
        p = thumb_dir / f"probe_{i:02d}_{ts:.2f}s.png"
        if extract_frame(video_path, ts, p):
            with Image.open(p) as im:
                sharp = laplacian_sharpness(im.resize((480, 270)))
            scored.append({"timestamp": ts, "sharpness": round(sharp, 2), "path": str(p.resolve())})

    # Greedy spaced selection so candidates aren't all from the same second
    scored.sort(key=lambda x: x["sharpness"], reverse=True)
    min_gap = max(0.8, duration / (count * 2.2))
    selected: list[dict[str, Any]] = []
    for item in scored:
        if all(abs(item["timestamp"] - s["timestamp"]) >= min_gap for s in selected):
            selected.append(item)
        if len(selected) >= count:
            break
    selected.sort(key=lambda x: x["timestamp"])

    # Build 3x2 labeled contact sheet
    if selected:
        tw, th = 426, 240
        cols = 3
        rows = (len(selected) + cols - 1) // cols
        sheet = Image.new("RGB", (cols * tw, rows * (th + 28)), (11, 15, 25))
        draw = ImageDraw.Draw(sheet)
        for idx, item in enumerate(selected):
            r, c = divmod(idx, cols)
            x, y = c * tw, r * (th + 28)
            with Image.open(item["path"]) as im:
                tile = im.convert("RGB").resize((tw, th), Image.Resampling.LANCZOS)
                sheet.paste(tile, (x, y + 28))
            draw.text((x + 10, y + 6), f"#{idx+1} t={item['timestamp']:.2f}s | sharp={item['sharpness']:.0f}", fill=(56, 189, 248))
        sheet.save(thumb_dir / "candidates_sheet.png")
    return selected


def to_data_uri(img_path: Path) -> str:
    b64 = base64.b64encode(img_path.read_bytes()).decode("ascii")
    return f"data:image/png;base64,{b64}"


def render_html_thumbnail(
    face_png: Path,
    screen_png: Path | None,
    thumb_cfg: dict[str, Any],
    brand: dict[str, Any],
    out_png: Path,
) -> None:
    comp_dir = WORK_DIR / "thumbs" / "comp"
    comp_dir.mkdir(parents=True, exist_ok=True)
    gsap_src = GRAPHICS_DIR / "vendor" / "gsap.min.js"
    if gsap_src.exists():
        shutil.copy2(gsap_src, comp_dir / "gsap.min.js")
    tokens_css = GRAPHICS_DIR / "vendor" / "frappe-tokens.css"
    if tokens_css.exists():
        shutil.copy2(tokens_css, comp_dir / "frappe-tokens.css")
    fonts_src = GRAPHICS_DIR / "vendor" / "fonts"
    if fonts_src.exists():
        shutil.copytree(fonts_src, comp_dir / "fonts", dirs_exist_ok=True)

    tpl = (GRAPHICS_DIR / "thumbnail" / "index.html").read_text(encoding="utf-8")
    payload = {
        "brand": brand,
        "props": {
            "headline": thumb_cfg.get("headline", "EDIT VIDEOS WITH AI"),
            "subline": thumb_cfg.get("subline", "ZERO FRAME LOSS"),
            "badge": thumb_cfg.get("badge", "2026 WORKFLOW"),
            "accent": thumb_cfg.get("accent") or brand["colors"]["accent"],
            "face_uri": to_data_uri(face_png),
            "screen_uri": to_data_uri(screen_png) if screen_png and screen_png.exists() else "",
        },
    }
    html = tpl.replace("__PROPS_JSON__", json.dumps(payload, ensure_ascii=False))
    (comp_dir / "index.html").write_text(html, encoding="utf-8")
    save_json(
        comp_dir / "hyperframes.json",
        {
            "$schema": "https://hyperframes.heygen.com/schema/hyperframes.json",
            "paths": {"blocks": "compositions", "components": "components", "assets": "assets"},
        },
    )

    env = ensure_hyperframes_env()
    hf_bin = str(ROOT_DIR / "node_modules" / ".bin" / "hyperframes")
    frames_dir = WORK_DIR / "thumbs" / "rendered_frames"
    if frames_dir.exists():
        shutil.rmtree(frames_dir)
    run_cmd(
        [
            hf_bin,
            "render",
            str(comp_dir),
            "--format",
            "png-sequence",
            "--fps",
            "1",
            "--quality",
            "delivery",
            "--workers",
            "1",
            "--output",
            str(frames_dir),
        ],
        env=env,
    )
    pngs = sorted(frames_dir.glob("*.png"))
    if not pngs:
        raise RuntimeError(f"HyperFrames thumbnail render produced no PNGs in {frames_dir}")
    shutil.copy2(pngs[0], out_png)


def build_safe_zone_qa(thumb_png: Path, qa_png: Path) -> None:
    """Render YouTube safe-zone overlay + 200px smartphone light/dark feed readability simulator."""
    with Image.open(thumb_png) as raw_im:
        thumb = raw_im.convert("RGB").resize((1280, 720), Image.Resampling.LANCZOS)

    # Full-size preview with YouTube UI overlays (bottom-right duration badge + red progress bar)
    annotated = thumb.copy()
    draw_a = ImageDraw.Draw(annotated)
    # Red progress bar along bottom edge
    draw_a.rectangle([0, 706, 820, 720], fill=(255, 0, 51))
    # Bottom-right duration pill safe zone
    draw_a.rounded_rectangle([1115, 628, 1258, 692], radius=10, fill=(10, 10, 10))
    draw_a.text((1144, 650), "14:28", fill=(255, 255, 255))
    # Dashed safe-zone warning box
    draw_a.rectangle([1085, 608, 1272, 704], outline=(245, 158, 11), width=3)

    # Smartphone 200px simulation (dark & light YouTube cards)
    sm = thumb.resize((200, 112), Image.Resampling.LANCZOS)
    qa = Image.new("RGB", (1340, 960), (15, 18, 28))
    dq = ImageDraw.Draw(qa)
    dq.text((30, 14), "YOUTUBE SAFE-ZONE CHECK (avoid yellow bottom-right timestamp box)", fill=(248, 250, 252))
    qa.paste(annotated, (30, 40))

    # Dark feed card
    dq.text((30, 780), "SMARTPHONE TEST (200px wide - Dark Feed)", fill=(148, 163, 184))
    dq.rounded_rectangle([30, 804, 460, 936], radius=12, fill=(15, 15, 15), outline=(45, 50, 62))
    qa.paste(sm, (42, 814))
    dq.text((254, 822), "Your Video Title Here...", fill=(241, 245, 249))
    dq.text((254, 848), "Channel Name · 48K views", fill=(148, 163, 184))

    # Light feed card
    dq.text((510, 780), "SMARTPHONE TEST (200px wide - Light Feed)", fill=(148, 163, 184))
    dq.rounded_rectangle([510, 804, 940, 936], radius=12, fill=(255, 255, 255), outline=(203, 213, 225))
    qa.paste(sm, (522, 814))
    dq.text((734, 822), "Your Video Title Here...", fill=(15, 23, 42))
    dq.text((734, 848), "Channel Name · 48K views", fill=(100, 116, 139))

    qa.save(qa_png)


def main() -> None:
    parser = argparse.ArgumentParser(description="Extract sharpest face frames, build contact sheet, and render thumbnail + safe-zone QA")
    parser.add_argument("--edl", default=str(WORK_DIR / "edl.json"))
    parser.add_argument("--timestamp", type=float, default=None, help="Explicit talking-head timestamp to use")
    parser.add_argument("--screen-timestamp", type=float, default=None, help="Explicit screen timestamp to embed")
    parser.add_argument("--output", default=str(OUTPUT_DIR / "thumbnail.png"))
    args = parser.parse_args()

    ensure_dirs()
    brand = load_brand()
    manifest = load_json(WORK_DIR / "manifest.json")
    edl = load_json(Path(args.edl)) if Path(args.edl).exists() else {}
    thumb_cfg = edl.get("thumbnail", {})

    cam_path = Path(manifest["cam"]["path"])
    cam_dur = float(manifest["cam"]["duration"])
    candidates = extract_top_candidates(cam_path, cam_dur, count=6)

    if args.timestamp is not None or thumb_cfg.get("candidate_timestamp_sec") is not None:
        ts = float(args.timestamp if args.timestamp is not None else thumb_cfg["candidate_timestamp_sec"])
        chosen_face = WORK_DIR / "thumbs" / "chosen_face.png"
        extract_frame(cam_path, ts, chosen_face)
    elif candidates:
        # Pick sharpest candidate overall
        best = max(candidates, key=lambda c: c["sharpness"])
        chosen_face = Path(best["path"])
    else:
        raise RuntimeError("Could not extract any candidate frames from camera footage.")

    screen_png: Path | None = None
    if manifest.get("screen"):
        screen_path = Path(manifest["screen"]["path"])
        sts = float(args.screen_timestamp if args.screen_timestamp is not None else thumb_cfg.get("screen_timestamp_sec", manifest["screen"]["duration"] * 0.5))
        screen_png = WORK_DIR / "thumbs" / "chosen_screen.png"
        extract_frame(screen_path, sts, screen_png)

    out_png = Path(args.output).resolve()
    qa_png = out_png.with_name(out_png.stem + "_qa.png")
    render_html_thumbnail(chosen_face, screen_png, thumb_cfg, brand, out_png)
    build_safe_zone_qa(out_png, qa_png)

    save_json(
        WORK_DIR / "thumbs" / "thumbnail_meta.json",
        {
            "chosen_face": str(chosen_face.resolve()),
            "chosen_screen": str(screen_png.resolve()) if screen_png else None,
            "candidates_sheet": str((WORK_DIR / "thumbs" / "candidates_sheet.png").resolve()),
            "thumbnail": str(out_png),
            "thumbnail_qa": str(qa_png),
            "candidates": candidates,
        },
    )
    print(f"[thumbs] Candidates sheet -> {WORK_DIR / 'thumbs' / 'candidates_sheet.png'}")
    print(f"[thumbs] Thumbnail (1280x720) -> {out_png}")
    print(f"[thumbs] Mobile & Safe-Zone QA -> {qa_png}")


if __name__ == "__main__":
    main()
