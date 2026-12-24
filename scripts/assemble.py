#!/usr/bin/env python3
"""Deterministic FFmpeg assembly engine for screencast + talking-head edits.

Supports:
  - Layouts per cut: talking_head (optional punch-in zoom), pip (screen + rounded talking-head bubble),
    screen_only, split (70/30 side-by-side), or source (single-file screencast).
  - Speed-ramping (e.g. 1.75x) for SILENT_ACTION screen demos so silent coding is preserved, never lost!
  - Full-screen HyperFrames intro & explainer inserts between cuts.
  - Transparent HyperFrames alpha overlays (WebM VP9 decoded with -c:v libvpx-vp9 before -i).
  - ElevenLabs SFX mixing at exact output timestamps.
  - Word-level ASS captions burned in LAST.
  - Same-frame audio/video cutting + 30ms audio edge fades (zero pops, zero lip-sync drift).
"""

from __future__ import annotations

import argparse
from pathlib import Path
from typing import Any

from PIL import Image, ImageDraw, ImageFilter

from common import (
    OUTPUT_DIR,
    WORK_DIR,
    ensure_dirs,
    ffprobe_info,
    load_brand,
    load_json,
    measure_loudness,
    run_cmd,
    save_json,
)


def make_rounded_pip_masks(brand: dict[str, Any]) -> tuple[Path, Path]:
    """Generate deterministic rounded-rectangle alpha mask and brand-colored border frame for PiP."""
    pip = brand["pip"]
    w = int(pip["width"])
    h = int(pip["height"])
    r = int(pip["border_radius"])
    bw = int(pip["border_width"])
    color_hex = pip["border_color"].lstrip("#")
    rgb = tuple(int(color_hex[i : i + 2], 16) for i in (0, 2, 4))

    mask_path = WORK_DIR / f"pip_mask_{w}x{h}_r{r}.png"
    border_path = WORK_DIR / f"pip_border_{w}x{h}_r{r}_b{bw}.png"

    mask = Image.new("L", (w, h), 0)
    draw_m = ImageDraw.Draw(mask)
    draw_m.rounded_rectangle([0, 0, w - 1, h - 1], radius=r, fill=255)
    mask.save(mask_path)

    outer_w, outer_h = w + bw * 2, h + bw * 2
    border = Image.new("RGBA", (outer_w, outer_h), (0, 0, 0, 0))
    draw_b = ImageDraw.Draw(border)
    draw_b.rounded_rectangle(
        [0, 0, outer_w - 1, outer_h - 1],
        radius=r + bw,
        fill=(*rgb, 255),
    )
    draw_b.rounded_rectangle(
        [bw, bw, outer_w - bw - 1, outer_h - bw - 1],
        radius=r,
        fill=(0, 0, 0, 0),
    )
    border.save(border_path)
    return mask_path, border_path


def make_frosted_pip_assets(brand: dict[str, Any]) -> dict[str, Path]:
    """Generate 4x-supersampled anti-aliased masks, layered drop shadow, and frosted glass specular mat PNGs."""
    pip = brand["pip"]
    in_w, in_h = int(pip["width"]), int(pip["height"])
    pad = int(pip.get("mat_pad", 10))
    out_w, out_h = in_w + 2 * pad, in_h + 2 * pad
    r_in = int(pip.get("border_radius", 8))
    r_out = int(pip.get("outer_radius", 14))
    sh_pad = 48
    sh_w, sh_h = out_w + 2 * sh_pad, out_h + 2 * sh_pad
    s = 4

    asset_dir = WORK_DIR / "pip_glass_assets"
    asset_dir.mkdir(parents=True, exist_ok=True)
    in_mask_path = asset_dir / f"photo_mask_{in_w}x{in_h}_r{r_in}.png"
    out_mask_path = asset_dir / f"glass_mask_{out_w}x{out_h}_r{r_out}.png"
    shadow_path = asset_dir / f"glass_shadow_{out_w}x{out_h}_r{r_out}.png"
    mat_path = asset_dir / f"glass_mat_{out_w}x{out_h}_p{pad}_r{r_in}_{r_out}.png"

    # 1. Inner portrait photo alpha mask
    in_mask_hi = Image.new("L", (in_w * s, in_h * s), 0)
    ImageDraw.Draw(in_mask_hi).rounded_rectangle(
        [0, 0, in_w * s - 1, in_h * s - 1], radius=r_in * s, fill=255
    )
    in_mask = in_mask_hi.resize((in_w, in_h), Image.Resampling.LANCZOS)
    in_mask.save(in_mask_path)

    # 2. Outer glass rounded-rect alpha mask
    out_mask_hi = Image.new("L", (out_w * s, out_h * s), 0)
    ImageDraw.Draw(out_mask_hi).rounded_rectangle(
        [0, 0, out_w * s - 1, out_h * s - 1], radius=r_out * s, fill=255
    )
    out_mask = out_mask_hi.resize((out_w, out_h), Image.Resampling.LANCZOS)
    out_mask.save(out_mask_path)

    # 3. Layered soft drop shadow
    sh_wide = Image.new("RGBA", (sh_w, sh_h), (0, 0, 0, 0))
    ImageDraw.Draw(sh_wide).rounded_rectangle(
        [sh_pad, sh_pad + 14, sh_pad + out_w - 1, sh_pad + out_h - 1 + 14],
        radius=r_out,
        fill=(0, 0, 0, 195),
    )
    sh_wide = sh_wide.filter(ImageFilter.GaussianBlur(radius=22))
    sh_tight = Image.new("RGBA", (sh_w, sh_h), (0, 0, 0, 0))
    ImageDraw.Draw(sh_tight).rounded_rectangle(
        [sh_pad, sh_pad + 4, sh_pad + out_w - 1, sh_pad + out_h - 1 + 4],
        radius=r_out,
        fill=(0, 0, 0, 145),
    )
    sh_tight = sh_tight.filter(ImageFilter.GaussianBlur(radius=6))
    Image.alpha_composite(sh_wide, sh_tight).save(shadow_path)

    # 4. Frosted glass mat gradient + crisp specular rim
    mat = Image.new("RGBA", (out_w, out_h), (0, 0, 0, 0))
    px_mat = mat.load()
    om_px = out_mask.load()
    for y in range(out_h):
        ny = y / max(1, out_h - 1)
        for x in range(out_w):
            a_mask = om_px[x, y]
            if a_mask == 0:
                continue
            nx = x / max(1, out_w - 1)
            t = 0.55 * ny + 0.45 * nx
            if t < 0.35:
                k = t / 0.35
                r = int(round(190 * (1 - k) + 24 * k))
                g = int(round(196 * (1 - k) + 27 * k))
                b = int(round(210 * (1 - k) + 34 * k))
                a = int(round(58 * (1 - k) + 178 * k))
            else:
                k = (t - 0.35) / 0.65
                r = int(round(24 * (1 - k) + 12 * k))
                g = int(round(27 * (1 - k) + 14 * k))
                b = int(round(34 * (1 - k) + 18 * k))
                a = int(round(178 * (1 - k) + 214 * k))
            px_mat[x, y] = (r, g, b, int(a * a_mask / 255))

    rim_hi = Image.new("RGBA", (out_w * s, out_h * s), (0, 0, 0, 0))
    dr = ImageDraw.Draw(rim_hi)
    dr.rounded_rectangle(
        [0, 0, out_w * s - 1, out_h * s - 1],
        radius=r_out * s,
        outline=(255, 255, 255, 58),
        width=s,
    )
    dr.rounded_rectangle(
        [(pad - 1) * s, (pad - 1) * s, (pad + in_w) * s, (pad + in_h) * s],
        radius=(r_in + 1) * s,
        outline=(0, 0, 0, 150),
        width=s,
    )
    rim = rim_hi.resize((out_w, out_h), Image.Resampling.LANCZOS)

    spec = Image.new("RGBA", (out_w, out_h), (0, 0, 0, 0))
    spx = spec.load()
    for x in range(r_out // 2, out_w - r_out // 2):
        fade = max(0.0, 1.0 - (x / out_w) * 0.65)
        alpha = int(round(105 * fade))
        if om_px[x, 1] > 128:
            spx[x, 1] = (255, 255, 255, alpha)
    for y in range(r_out // 2, out_h // 2):
        fade = max(0.0, 1.0 - (y / (out_h * 0.5)))
        alpha = int(round(65 * fade))
        if om_px[1, y] > 128:
            spx[1, y] = (255, 255, 255, alpha)

    mat = Image.alpha_composite(Image.alpha_composite(mat, rim), spec)
    mat.save(mat_path)

    return {
        "in_mask": in_mask_path,
        "out_mask": out_mask_path,
        "shadow": shadow_path,
        "mat": mat_path,
    }


def pip_xy(brand: dict[str, Any], box_w: int | None = None, box_h: int | None = None) -> tuple[int, int]:
    cw, ch = int(brand["canvas"]["width"]), int(brand["canvas"]["height"])
    pw = int(box_w if box_w is not None else brand["pip"]["width"])
    ph = int(box_h if box_h is not None else brand["pip"]["height"])
    mx, my = int(brand["pip"]["margin_x"]), int(brand["pip"]["margin_y"])
    corner = brand["pip"].get("corner", "bottom-left")
    if corner == "bottom-left":
        return mx, ch - ph - my
    if corner == "top-right":
        return cw - pw - mx, my
    if corner == "top-left":
        return mx, my
    return cw - pw - mx, ch - ph - my


def atempo_chain(speed: float) -> str:
    """Build valid FFmpeg atempo filter chain (each filter supports 0.5..2.0)."""
    parts: list[str] = []
    rem = float(speed)
    while rem > 2.0:
        parts.append("atempo=2.0")
        rem /= 2.0
    while rem < 0.5:
        parts.append("atempo=0.5")
        rem /= 0.5
    parts.append(f"atempo={rem:.4f}")
    return ",".join(parts)


def render_cut_segment(
    cut: dict[str, Any],
    seg_path: Path,
    *,
    manifest: dict[str, Any],
    audio_wav: Path,
    brand: dict[str, Any],
    pip_mask: Path,
    pip_border: Path,
    glass_assets: dict[str, Path] | None = None,
) -> float:
    """Render one frame-aligned cut segment with chosen layout, optional zoom/speed, and clean audio fades."""
    cw, ch, fps = int(brand["canvas"]["width"]), int(brand["canvas"]["height"]), int(brand["canvas"]["fps"])
    start = max(0.0, float(cut["start"]))
    end = float(cut["end"])
    src_dur = max(0.08, end - start)
    speed = float(cut.get("speed", 1.0))
    out_dur = src_dur / speed
    zoom = float(cut.get("zoom", 1.0))
    fade_s = min(float(brand["audio"].get("cut_fade_ms", 30)) / 1000.0, out_dur * 0.25)

    mode = manifest["mode"]
    cam_path = Path(manifest["cam"]["path"])
    screen_path = Path(manifest["screen"]["path"]) if manifest.get("screen") else cam_path
    layout = cut.get("layout") or ("pip" if mode == "dual" else "source")
    if mode == "single" and layout in ("pip", "screen_only", "split"):
        layout = "source"

    # Build audio filter for this segment (from mastered clean WAV; input is fast-sought via -ss/-t)
    af_parts = [f"atrim=start=0:end={src_dur:.4f}", "asetpts=PTS-STARTPTS"]
    if abs(speed - 1.0) > 1e-3:
        af_parts.append(atempo_chain(speed))
    if fade_s > 0.002:
        af_parts.append(f"afade=t=in:st=0:d={fade_s:.4f}")
        af_parts.append(f"afade=t=out:st={max(0.0, out_dur - fade_s):.4f}:d={fade_s:.4f}")
    af_expr = ",".join(af_parts)

    pts_expr = f"(PTS-STARTPTS)/{speed:.5f}" if abs(speed - 1.0) > 1e-3 else "PTS-STARTPTS"
    in_seek = ["-ss", f"{start:.4f}", "-t", f"{src_dur + 0.15:.4f}"]

    def scale_fill(label_in: str, w: int, h: int, z: float, label_out: str) -> str:
        sw = int(round(w * z / 2.0) * 2)
        sh = int(round(h * z / 2.0) * 2)
        return (
            f"[{label_in}]trim=start=0:end={src_dur:.4f},setpts={pts_expr},"
            f"fps={fps},scale={sw}:{sh}:force_original_aspect_ratio=increase,"
            f"crop={w}:{h},setsar=1[{label_out}]"
        )

    if layout in ("talking_head", "source"):
        fc = f"{scale_fill('0:v', cw, ch, zoom, 'vout')};[1:a]{af_expr}[aout]"
        inputs = [*in_seek, "-i", str(cam_path), *in_seek, "-i", str(audio_wav)]
    elif layout == "screen_only":
        fc = f"{scale_fill('0:v', cw, ch, zoom, 'vout')};[1:a]{af_expr}[aout]"
        inputs = [*in_seek, "-i", str(screen_path), *in_seek, "-i", str(audio_wav)]
    elif layout == "split":
        left_w = int(round(cw * 0.68 / 2.0) * 2)
        right_w = cw - left_w
        fc = ";".join(
            [
                scale_fill("0:v", left_w, ch, 1.0, "vscr"),
                scale_fill("1:v", right_w, ch, max(1.0, zoom), "vcam"),
                "[vscr][vcam]hstack=inputs=2[vout]",
                f"[2:a]{af_expr}[aout]",
            ]
        )
        inputs = [*in_seek, "-i", str(screen_path), *in_seek, "-i", str(cam_path), *in_seek, "-i", str(audio_wav)]
    else:  # "pip" (frosted_glass 4:5 portrait card by default, or classic rounded bubble)
        pip_cfg = brand["pip"]
        if pip_cfg.get("style", "frosted_glass") == "frosted_glass" and glass_assets:
            in_w, in_h = int(pip_cfg["width"]), int(pip_cfg["height"])
            pad = int(pip_cfg.get("mat_pad", 10))
            out_w, out_h = in_w + 2 * pad, in_h + 2 * pad
            out_x, out_y = pip_xy(brand, out_w, out_h)
            in_x, in_y = out_x + pad, out_y + pad
            sh_pad = 48
            sh_x, sh_y = out_x - sh_pad, out_y - sh_pad
            blur_sigma = float(pip_cfg.get("blur_sigma", 18))
            cam_w = int(manifest["cam"].get("width") or cw)
            cam_h = int(manifest["cam"].get("height") or ch)
            cam_cx = float(pip_cfg.get("cam_center_x", 0.5))
            cam_cy = float(pip_cfg.get("cam_center_y", 0.46))
            z = max(1.0, zoom)
            crop_h = int(round((cam_h / z) / 2.0) * 2)
            crop_w = int(round((crop_h * (in_w / in_h)) / 2.0) * 2)
            crop_x = max(0, min(cam_w - crop_w, int(round(cam_w * cam_cx)) - crop_w // 2))
            crop_y = max(0, min(cam_h - crop_h, int(round(cam_h * cam_cy)) - crop_h // 2))
            n_frames = max(1, round(out_dur * fps))
            fc = ";".join(
                [
                    f"[0:v]trim=start=0:end={src_dur:.4f},setpts={pts_expr},fps={fps},"
                    f"scale={cw}:{ch}:force_original_aspect_ratio=increase,crop={cw}:{ch},setsar=1,split=2[vscr][vscr_b]",
                    f"[vscr_b]crop={out_w}:{out_h}:{out_x}:{out_y},gblur=sigma={blur_sigma:.1f},format=rgba[vblur_rgba]",
                    "[4:v]format=gray[omask]",
                    "[vblur_rgba][omask]alphamerge[vblur_cut]",
                    f"[1:v]trim=start=0:end={src_dur:.4f},setpts={pts_expr},fps={fps},"
                    f"crop={crop_w}:{crop_h}:{crop_x}:{crop_y},scale={in_w}:{in_h}:flags=lanczos,setsar=1,format=rgba[vcam_rgba]",
                    "[3:v]format=gray[imask]",
                    "[vcam_rgba][imask]alphamerge[vcam_cut]",
                    f"[vscr][5:v]overlay=x={sh_x}:y={sh_y}:shortest=1[v1]",
                    f"[v1][vblur_cut]overlay=x={out_x}:y={out_y}:shortest=1[v2]",
                    f"[v2][6:v]overlay=x={out_x}:y={out_y}:shortest=1[v3]",
                    f"[v3][vcam_cut]overlay=x={in_x}:y={in_y}:shortest=1,format=yuv420p,trim=end_frame={n_frames}[vout]",
                    f"[2:a]{af_expr}[aout]",
                ]
            )
            inputs = [
                *in_seek,
                "-i",
                str(screen_path),
                *in_seek,
                "-i",
                str(cam_path),
                *in_seek,
                "-i",
                str(audio_wav),
                "-loop",
                "1",
                "-i",
                str(glass_assets["in_mask"]),
                "-loop",
                "1",
                "-i",
                str(glass_assets["out_mask"]),
                "-loop",
                "1",
                "-i",
                str(glass_assets["shadow"]),
                "-loop",
                "1",
                "-i",
                str(glass_assets["mat"]),
            ]
        else:
            pw, ph = int(pip_cfg["width"]), int(pip_cfg["height"])
            bw = int(pip_cfg["border_width"])
            px, py = pip_xy(brand)
            fc = ";".join(
                [
                    scale_fill("0:v", cw, ch, 1.0, "vscr"),
                    scale_fill("1:v", pw, ph, max(1.0, zoom), "vcam_raw"),
                    "[vcam_raw]format=rgba[vcam_rgba]",
                    "[3:v]format=gray[pmask]",
                    "[vcam_rgba][pmask]alphamerge[vpip]",
                    f"[vscr][vpip]overlay=x={px}:y={py}:shortest=1[vtmp]",
                    f"[vtmp][4:v]overlay=x={px - bw}:y={py - bw}:shortest=1,format=yuv420p[vout]",
                    f"[2:a]{af_expr}[aout]",
                ]
            )
            inputs = [
                *in_seek,
                "-i",
                str(screen_path),
                *in_seek,
                "-i",
                str(cam_path),
                *in_seek,
                "-i",
                str(audio_wav),
                "-loop",
                "1",
                "-i",
                str(pip_mask),
                "-loop",
                "1",
                "-i",
                str(pip_border),
            ]

    cmd = [
        "ffmpeg",
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        *inputs,
        "-filter_complex",
        fc,
        "-map",
        "[vout]",
        "-map",
        "[aout]",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "17",
        "-pix_fmt",
        "yuv420p",
        "-r",
        str(fps),
        "-c:a",
        "pcm_s16le",
        "-ar",
        "48000",
        "-ac",
        "2",
        "-t",
        f"{out_dur:.4f}",
        str(seg_path),
    ]
    run_cmd(cmd)
    return ffprobe_info(seg_path)["duration"]


def normalize_graphic_segment(graphic_mp4: Path, out_seg: Path, brand: dict[str, Any]) -> float:
    """Conform a full-screen HyperFrames MP4 (intro / explainer insert) to exact concat stream specs + silent audio."""
    cw, ch, fps = int(brand["canvas"]["width"]), int(brand["canvas"]["height"]), int(brand["canvas"]["fps"])
    info = ffprobe_info(graphic_mp4)
    dur = float(info["duration"])
    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            str(graphic_mp4),
            "-f",
            "lavfi",
            "-i",
            f"anullsrc=r=48000:cl=stereo:d={dur:.4f}",
            "-vf",
            f"scale={cw}:{ch}:force_original_aspect_ratio=decrease,pad={cw}:{ch}:(ow-iw)/2:(oh-ih)/2,fps={fps},setsar=1",
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "17",
            "-pix_fmt",
            "yuv420p",
            "-r",
            str(fps),
            "-c:a",
            "pcm_s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-shortest",
            str(out_seg),
        ]
    )
    return ffprobe_info(out_seg)["duration"]


def map_words_to_output(words: list[dict[str, Any]], timeline_entries: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Project source word timestamps onto exact output timeline timestamps."""
    mapped: list[dict[str, Any]] = []
    for entry in timeline_entries:
        if entry["kind"] != "cut":
            continue
        s0, s1 = entry["source_start"], entry["source_end"]
        o0 = entry["output_start"]
        spd = entry.get("speed", 1.0)
        for w in words:
            ws, we = float(w["start"]), float(w["end"])
            if we <= s0 or ws >= s1:
                continue
            cs = max(ws, s0)
            ce = min(we, s1)
            if ce - cs < 0.02:
                continue
            mapped.append(
                {
                    "word": w["word"],
                    "start": round(o0 + (cs - s0) / spd, 3),
                    "end": round(o0 + (ce - s0) / spd, 3),
                    "speaker": w.get("speaker", "S0"),
                    "cut_id": entry["id"],
                }
            )
    return mapped


def resolve_overlay_start(ov: dict[str, Any], mapped_words: list[dict[str, Any]]) -> float:
    """Resolve overlay start time either directly (`at_output_sec`) or anchored to a payoff word."""
    if ov.get("at_output_sec") is not None:
        return max(0.0, float(ov["at_output_sec"]))
    anchor = (ov.get("anchor_word") or "").strip().lower()
    reveal = float(ov.get("reveal_sec", 0.35))
    if anchor:
        for w in mapped_words:
            clean = w["word"].lower().strip(".,!?;:\"'()[]")
            if clean == anchor or anchor in clean:
                return max(0.0, round(float(w["start"]) - reveal, 3))
    return 0.0


def fmt_ass_time(sec: float) -> str:
    sec = max(0.0, sec)
    h = int(sec // 3600)
    m = int((sec % 3600) // 60)
    s = sec % 60
    return f"{h}:{m:02d}:{s:05.2f}"


def write_ass_captions(mapped_words: list[dict[str, Any]], brand: dict[str, Any], ass_path: Path) -> None:
    cw, ch = int(brand["canvas"]["width"]), int(brand["canvas"]["height"])
    cap = brand["captions"]
    font = cap.get("font_name", "DejaVu Sans")
    size = int(cap.get("font_size", 52))
    margin_v = int(cap.get("margin_bottom", 64))
    max_words = int(cap.get("max_words_per_line", 5))

    header = f"""[Script Info]
ScriptType: v4.00+
PlayResX: {cw}
PlayResY: {ch}
WrapStyle: 0

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,{font},{size},&H00FFFFFF,&H0038BDF8,&H00121826,&H900B0F19,1,0,0,0,100,100,0,0,1,4,2,2,80,80,{margin_v},1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
"""
    lines = [header]
    # Filter out synthetic offline placeholders like [speech_segment_1]
    clean_words = [w for w in mapped_words if not (w["word"].startswith("[") and w["word"].endswith("]"))]

    chunks: list[list[dict[str, Any]]] = []
    cur: list[dict[str, Any]] = []
    for w in clean_words:
        if cur:
            prev = cur[-1]
            crossed_cut = w.get("cut_id") != prev.get("cut_id")
            ended_sentence = prev["word"].endswith((".", "?", "!"))
            if len(cur) >= max_words or (w["start"] - prev["end"]) > 0.55 or crossed_cut or ended_sentence:
                chunks.append(cur)
                cur = []
        cur.append(w)
    if cur:
        chunks.append(cur)

    for chunk in chunks:
        st = chunk[0]["start"]
        en = max(st + 0.25, chunk[-1]["end"])
        text = " ".join(w["word"] for w in chunk).replace("{", "").replace("}", "")
        lines.append(f"Dialogue: 0,{fmt_ass_time(st)},{fmt_ass_time(en)},Default,,0,0,0,,{text}")

    ass_path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def main() -> None:
    parser = argparse.ArgumentParser(description="Assemble final edited MP4 from work/edl.json")
    parser.add_argument("--edl", default=str(WORK_DIR / "edl.json"))
    parser.add_argument("--output", default=str(OUTPUT_DIR / "final.mp4"))
    parser.add_argument("--no-captions", action="store_true")
    args = parser.parse_args()

    ensure_dirs()
    brand = load_brand()
    manifest = load_json(WORK_DIR / "manifest.json")
    edl = load_json(Path(args.edl))
    audio_meta = load_json(WORK_DIR / "audio_meta.json") if (WORK_DIR / "audio_meta.json").exists() else {}
    graphics_manifest = load_json(WORK_DIR / "graphics_manifest.json") if (WORK_DIR / "graphics_manifest.json").exists() else {}
    sfx_manifest = load_json(WORK_DIR / "sfx_manifest.json") if (WORK_DIR / "sfx_manifest.json").exists() else {}
    words = load_json(WORK_DIR / "words.json") if (WORK_DIR / "words.json").exists() else []

    audio_wav = Path(audio_meta.get("audio_clean_wav") or manifest["audio_raw_wav"])
    seg_dir = WORK_DIR / "segments"
    seg_dir.mkdir(parents=True, exist_ok=True)
    pip_mask, pip_border = make_rounded_pip_masks(brand)
    glass_assets = (
        make_frosted_pip_assets(brand)
        if brand.get("pip", {}).get("style", "frosted_glass") == "frosted_glass"
        else None
    )

    timeline_entries: list[dict[str, Any]] = []
    seg_files: list[Path] = []
    sfx_events: list[dict[str, Any]] = []
    cursor = 0.0

    # 1. Optional Intro
    if edl.get("intro") and "intro" in graphics_manifest:
        intro_seg = seg_dir / "000_intro.mkv"
        dur = normalize_graphic_segment(Path(graphics_manifest["intro"]["path"]), intro_seg, brand)
        seg_files.append(intro_seg)
        timeline_entries.append(
            {
                "id": "intro",
                "kind": "intro",
                "output_start": round(cursor, 4),
                "output_end": round(cursor + dur, 4),
                "duration": dur,
                "graphic_path": graphics_manifest["intro"]["path"],
            }
        )
        if "intro" in sfx_manifest:
            sfx_events.append({"path": sfx_manifest["intro"], "at_sec": cursor + 0.05, "gain_db": float(brand["audio"].get("sfx_gain_db", -12.0))})
        cursor += dur

    # Index full-screen inserts by after_cut_id
    inserts_by_cut: dict[str, list[dict[str, Any]]] = {}
    for idx, ins in enumerate(edl.get("inserts", [])):
        ins_copy = dict(ins)
        ins_copy["_id"] = ins.get("id") or f"insert_{idx+1:02d}"
        inserts_by_cut.setdefault(str(ins.get("after_cut_id", "")), []).append(ins_copy)

    # 2. Render every cut segment + interleaved full-screen explainer inserts
    for idx, cut in enumerate(edl.get("cuts", []), 1):
        cid = str(cut.get("id") or f"cut_{idx:02d}")
        seg_path = seg_dir / f"{idx:03d}_{cid}.mkv"
        dur = render_cut_segment(
            cut,
            seg_path,
            manifest=manifest,
            audio_wav=audio_wav,
            brand=brand,
            pip_mask=pip_mask,
            pip_border=pip_border,
            glass_assets=glass_assets,
        )
        seg_files.append(seg_path)
        timeline_entries.append(
            {
                "id": cid,
                "kind": "cut",
                "layout": cut.get("layout", "source"),
                "speed": float(cut.get("speed", 1.0)),
                "source_start": float(cut["start"]),
                "source_end": float(cut["end"]),
                "output_start": round(cursor, 4),
                "output_end": round(cursor + dur, 4),
                "duration": dur,
                "beat": cut.get("beat", ""),
            }
        )
        cursor += dur

        for ins in inserts_by_cut.get(cid, []):
            iid = ins["_id"]
            if iid not in graphics_manifest:
                continue
            ins_seg = seg_dir / f"{idx:03d}_{iid}.mkv"
            idur = normalize_graphic_segment(Path(graphics_manifest[iid]["path"]), ins_seg, brand)
            seg_files.append(ins_seg)
            timeline_entries.append(
                {
                    "id": iid,
                    "kind": "insert",
                    "after_cut_id": cid,
                    "output_start": round(cursor, 4),
                    "output_end": round(cursor + idur, 4),
                    "duration": idur,
                    "graphic_path": graphics_manifest[iid]["path"],
                }
            )
            sfx_key = f"insert:{iid}"
            if sfx_key in sfx_manifest:
                sfx_events.append({"path": sfx_manifest[sfx_key], "at_sec": cursor + 0.05, "gain_db": float(brand["audio"].get("sfx_gain_db", -12.0))})
            cursor += idur

    if not seg_files:
        raise RuntimeError("EDL produced zero segments. Check work/edl.json `cuts`.")

    # 3. Concatenate base timeline (lossless stream copy since all segments share identical specs!)
    concat_list = WORK_DIR / "concat.txt"
    concat_list.write_text("\n".join(f"file '{p.resolve()}'" for p in seg_files) + "\n", encoding="utf-8")
    base_video = WORK_DIR / "base_concat.mkv"
    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            str(concat_list),
            "-c",
            "copy",
            str(base_video),
        ]
    )

    mapped_words = map_words_to_output(words, timeline_entries)
    save_json(WORK_DIR / "words_output.json", mapped_words)

    # 4. Resolve transparent overlays + captions + SFX in one clean final composite pass
    resolved_overlays: list[dict[str, Any]] = []
    for idx, ov in enumerate(edl.get("overlays", [])):
        oid = ov.get("id") or f"overlay_{idx+1:02d}"
        if oid not in graphics_manifest:
            continue
        start_t = resolve_overlay_start(ov, mapped_words)
        g = graphics_manifest[oid]
        resolved_overlays.append(
            {
                "id": oid,
                "path": g["path"],
                "format": g["format"],
                "alpha": bool(g.get("alpha", True)),
                "start_sec": start_t,
                "duration": float(g["duration"]),
            }
        )
        sfx_key = f"overlay:{oid}"
        if sfx_key in sfx_manifest:
            sfx_events.append({"path": sfx_manifest[sfx_key], "at_sec": start_t, "gain_db": float(brand["audio"].get("sfx_gain_db", -12.0))})

    captions_enabled = (not args.no_captions) and bool(edl.get("captions", {}).get("enabled", brand["captions"]["enabled"]))
    ass_path = WORK_DIR / "captions.ass"
    has_captions = False
    if captions_enabled and any(not (w["word"].startswith("[") and w["word"].endswith("]")) for w in mapped_words):
        write_ass_captions(mapped_words, brand, ass_path)
        has_captions = True

    cmd_inputs: list[str] = ["-i", str(base_video)]
    fc_parts: list[str] = []
    cur_v = "0:v"
    next_idx = 1

    # Composite HyperFrames alpha overlays (CRITICAL: decode VP9 alpha with -c:v libvpx-vp9 BEFORE -i)
    for o_i, ov in enumerate(resolved_overlays):
        if ov["format"] == "webm":
            cmd_inputs.extend(["-c:v", "libvpx-vp9"])
        cmd_inputs.extend(["-i", ov["path"]])
        ov_label = f"ov_{o_i}"
        out_label = f"v_after_ov_{o_i}"
        st = ov["start_sec"]
        en = st + ov["duration"]
        fc_parts.append(f"[{next_idx}:v]format=rgba,setpts=PTS-STARTPTS+{st:.4f}/TB[{ov_label}]")
        fc_parts.append(
            f"[{cur_v}][{ov_label}]overlay=0:0:enable='between(t,{st:.4f},{en:.4f})':eof_action=pass[{out_label}]"
        )
        cur_v = out_label
        next_idx += 1

    # Burn subtitles LAST (after overlays)
    if has_captions:
        escaped = str(ass_path.resolve()).replace("\\", "\\\\").replace(":", "\\:")
        fc_parts.append(f"[{cur_v}]ass='{escaped}'[v_final]")
        cur_v = "v_final"
    else:
        fc_parts.append(f"[{cur_v}]format=yuv420p[v_final]")
        cur_v = "v_final"

    # Mix ElevenLabs SFX into master audio
    if sfx_events:
        amix_inputs = ["[0:a]"]
        for s_i, ev in enumerate(sfx_events):
            cmd_inputs.extend(["-i", ev["path"]])
            delay_ms = max(0, int(round(float(ev["at_sec"]) * 1000)))
            gain_db = float(ev.get("gain_db", -12.0))
            lbl = f"sfx_{s_i}"
            fc_parts.append(f"[{next_idx}:a]adelay={delay_ms}|{delay_ms},volume={gain_db:.1f}dB[{lbl}]")
            amix_inputs.append(f"[{lbl}]")
            next_idx += 1
        fc_parts.append(f"{''.join(amix_inputs)}amix=inputs={len(amix_inputs)}:duration=first:normalize=0[a_final]")
        cur_a = "[a_final]"
    else:
        cur_a = "0:a"

    out_path = Path(args.output).resolve()
    out_path.parent.mkdir(parents=True, exist_ok=True)
    fps = int(brand["canvas"]["fps"])

    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            *cmd_inputs,
            "-filter_complex",
            ";".join(fc_parts),
            "-map",
            f"[{cur_v}]",
            "-map",
            cur_a,
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "-r",
            str(fps),
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-ar",
            "48000",
            "-movflags",
            "+faststart",
            str(out_path),
        ]
    )

    final_info = ffprobe_info(out_path)
    final_loudness = measure_loudness(out_path)
    timeline_map = {
        "output_video": str(out_path),
        "expected_duration": round(cursor, 4),
        "actual_duration": final_info["duration"],
        "measured_loudness": final_loudness,
        "entries": timeline_entries,
        "overlays": resolved_overlays,
        "sfx": sfx_events,
        "captions_burned": has_captions,
    }
    save_json(WORK_DIR / "timeline_map.json", timeline_map)

    print(f"[assemble] Rendered {out_path} ({final_info['duration']:.2f}s | expected {cursor:.2f}s)")
    print(
        f"[assemble] Loudness: {final_loudness['integrated_lufs']:.1f} LUFS | "
        f"True Peak: {final_loudness['true_peak_dbfs']:.1f} dBFS | "
        f"Overlays: {len(resolved_overlays)} | SFX: {len(sfx_events)} | Captions: {has_captions}"
    )


if __name__ == "__main__":
    main()
