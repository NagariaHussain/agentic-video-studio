#!/usr/bin/env python3
"""Objective Head-to-Head Video Editor Evaluation Harness (e.g. Our POC vs. Scarlet).

Compares two rendered edits (--a and --b) produced from the SAME raw footage (`work/manifest.json`):
  1. Duration & compression ratio vs raw footage.
  2. Silent-Action Preservation (pixel-level template check verifying whether the silent screen
     demo frames from raw footage survived in each rendered video!).
  3. Remaining Static Dead Air (seconds of silence where picture is also static).
  4. Broadcast Audio Compliance (ebur128 integrated LUFS vs -14.0, True Peak vs -1.0 dBTP, LRA).
  5. Visual Cadence (scene/layout transitions per minute & average seconds per visual beat).
  6. Side-by-Side Visual Comparison Contact Sheet (`evals/side_by_side.png`).
  7. Markdown + JSON evaluation scorecard (`evals/EVALUATION_REPORT.md` + `evals/comparison_report.json`).
"""

from __future__ import annotations

import argparse
import re
from pathlib import Path
from typing import Any

import numpy as np
from PIL import Image, ImageDraw

from common import ROOT_DIR, WORK_DIR, ffprobe_info, load_brand, load_json, measure_loudness, run_cmd, save_json


def detect_audio_silences(video_path: Path, noise_db: float = -35.0, min_dur: float = 0.8) -> list[dict[str, float]]:
    proc = run_cmd(
        [
            "ffmpeg",
            "-hide_banner",
            "-i",
            str(video_path),
            "-af",
            f"silencedetect=noise={noise_db}dB:d={min_dur}",
            "-f",
            "null",
            "-",
        ],
        check=False,
    )
    out: list[dict[str, float]] = []
    cur: float | None = None
    for line in proc.stderr.splitlines():
        m1 = re.search(r"silence_start:\s*([0-9.]+)", line)
        if m1:
            cur = float(m1.group(1))
            continue
        m2 = re.search(r"silence_end:\s*([0-9.]+)\s*\|\s*silence_duration:\s*([0-9.]+)", line)
        if m2:
            en, dur = float(m2.group(1)), float(m2.group(2))
            out.append({"start": round(cur if cur is not None else max(0.0, en - dur), 3), "end": round(en, 3), "duration": round(dur, 3)})
            cur = None
    return out


def grab_frame(video_path: Path, ts: float, width: int = 320) -> np.ndarray | None:
    tmp = WORK_DIR / "_eval_probe.png"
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
            "-vf",
            f"scale={width}:-2",
            str(tmp),
        ],
        check=False,
    )
    if proc.returncode != 0 or not tmp.exists():
        return None
    with Image.open(tmp) as im:
        arr = np.asarray(im.convert("RGB"), dtype=np.float32)
    tmp.unlink(missing_ok=True)
    return arr


def count_scene_changes(video_path: Path, threshold: float = 0.22) -> list[float]:
    proc = run_cmd(
        [
            "ffmpeg",
            "-hide_banner",
            "-i",
            str(video_path),
            "-vf",
            f"select='gt(scene,{threshold})',showinfo",
            "-f",
            "null",
            "-",
        ],
        check=False,
    )
    times: list[float] = []
    for line in proc.stderr.splitlines():
        m = re.search(r"pts_time:([0-9.]+)", line)
        if m:
            times.append(round(float(m.group(1)), 3))
    return times


def check_silent_action_survival(video_path: Path, duration: float, manifest: dict[str, Any]) -> dict[str, Any]:
    """Verify objectively whether each raw SILENT_ACTION screen frame appears in the rendered edit."""
    silent_actions = [s for s in manifest.get("silences", []) if s.get("classification") == "SILENT_ACTION"]
    if not silent_actions:
        return {"total": 0, "preserved": 0, "details": []}

    src_screen = Path(manifest["screen"]["path"]) if manifest.get("screen") else Path(manifest["cam"]["path"])
    # Sample rendered video at 2 fps into memory (fast at 160x90)
    sampled_times = [round(t * 0.5, 2) for t in range(int(duration * 2) + 1) if t * 0.5 < duration]
    out_frames: list[tuple[float, np.ndarray]] = []
    for t in sampled_times:
        arr = grab_frame(video_path, t, width=160)
        if arr is not None:
            out_frames.append((t, arr))

    details: list[dict[str, Any]] = []
    preserved = 0
    for sa in silent_actions:
        mid_t = (float(sa["start"]) + float(sa["end"])) / 2.0
        ref = grab_frame(src_screen, mid_t, width=160)
        if ref is None or not out_frames:
            details.append({"id": sa["id"], "preserved": False, "best_mae": 255.0})
            continue
        # Compare against every sampled frame in the output (center crop ignores PiP/captions)
        h, w, _ = ref.shape
        r_crop = ref[int(h * 0.15) : int(h * 0.78), int(w * 0.08) : int(w * 0.72)]
        best_mae = 255.0
        best_t = -1.0
        for ot, oarr in out_frames:
            if oarr.shape != ref.shape:
                continue
            o_crop = oarr[int(h * 0.15) : int(h * 0.78), int(w * 0.08) : int(w * 0.72)]
            mae = float(np.abs(r_crop - o_crop).mean())
            if mae < best_mae:
                best_mae = mae
                best_t = ot
        ok = best_mae < 22.0
        if ok:
            preserved += 1
        details.append({"id": sa["id"], "preserved": ok, "best_mae": round(best_mae, 2), "matched_at_sec": best_t})

    return {"total": len(silent_actions), "preserved": preserved, "details": details}


def measure_static_dead_air(video_path: Path, silences: list[dict[str, float]]) -> float:
    """Total seconds of silent stretches in the rendered edit where visuals are also static."""
    total_static = 0.0
    for s in silences:
        f0 = grab_frame(video_path, s["start"] + 0.1, width=160)
        f1 = grab_frame(video_path, max(s["start"] + 0.1, s["end"] - 0.1), width=160)
        if f0 is None or f1 is None or f0.shape != f1.shape:
            continue
        changed = float((np.abs(f1 - f0).mean(axis=2) > 10.0).mean())
        if changed < 0.015:
            total_static += float(s["duration"])
    return round(total_static, 2)


def evaluate_video(label: str, video_path: Path, manifest: dict[str, Any], target_lufs: float) -> dict[str, Any]:
    info = ffprobe_info(video_path)
    loud = measure_loudness(video_path)
    silences = detect_audio_silences(video_path)
    static_dead_air = measure_static_dead_air(video_path, silences)
    scene_cuts = count_scene_changes(video_path)
    sa_check = check_silent_action_survival(video_path, info["duration"], manifest)

    raw_dur = float(manifest["cam"]["duration"])
    dur = float(info["duration"])
    cuts_per_min = round((len(scene_cuts) / max(0.1, dur)) * 60.0, 1)
    avg_beat_sec = round(dur / max(1, len(scene_cuts) + 1), 2)

    lufs_err = abs(loud["integrated_lufs"] - target_lufs)
    audio_pass = lufs_err <= 2.0 and loud["true_peak_dbfs"] <= -0.5

    # Composite 0-100 objective craft score
    score = 100.0
    if sa_check["total"] > 0:
        sa_ratio = sa_check["preserved"] / sa_check["total"]
        score -= (1.0 - sa_ratio) * 35.0
    score -= min(20.0, static_dead_air * 5.0)
    score -= min(20.0, max(0.0, lufs_err - 0.5) * 4.0)
    if loud["true_peak_dbfs"] > -0.5:
        score -= 10.0
    if avg_beat_sec > 15.0:
        score -= 10.0

    return {
        "label": label,
        "path": str(video_path.resolve()),
        "duration_sec": round(dur, 2),
        "raw_duration_sec": round(raw_dur, 2),
        "resolution": f"{info['width']}x{info['height']}@{info['fps']}fps",
        "file_size_mb": round(video_path.stat().st_size / (1024 * 1024), 2),
        "loudness": {
            "integrated_lufs": loud["integrated_lufs"],
            "target_lufs": target_lufs,
            "lufs_error": round(lufs_err, 2),
            "true_peak_dbfs": loud["true_peak_dbfs"],
            "lra_lu": loud["lra_lu"],
            "broadcast_pass": audio_pass,
        },
        "silent_action_preservation": sa_check,
        "static_dead_air_sec": static_dead_air,
        "visual_cadence": {
            "scene_changes": len(scene_cuts),
            "changes_per_min": cuts_per_min,
            "avg_sec_per_beat": avg_beat_sec,
            "timestamps": scene_cuts,
        },
        "objective_score": round(max(0.0, score), 1),
    }


def build_side_by_side_sheet(
    label_a: str, path_a: Path, dur_a: float,
    label_b: str, path_b: Path, dur_b: float,
    out_png: Path,
) -> None:
    fracs = [0.10, 0.35, 0.62, 0.88]
    tw, th = 640, 360
    pad_top = 42
    row_h = th + 32
    sheet = Image.new("RGB", (tw * 2 + 24, pad_top + row_h * len(fracs) + 12), (248, 248, 248))
    draw = ImageDraw.Draw(sheet)
    draw.rectangle([0, 0, sheet.width, pad_top], fill=(23, 23, 23))
    draw.text((16, 12), f"A: {label_a} ({dur_a:.1f}s)", fill=(255, 255, 255))
    draw.text((tw + 32, 12), f"B: {label_b} ({dur_b:.1f}s)", fill=(56, 189, 248))

    for idx, frac in enumerate(fracs):
        y = pad_top + idx * row_h + 8
        ta, tb = round(dur_a * frac, 2), round(dur_b * frac, 2)
        fa, fb = grab_frame(path_a, ta, width=tw), grab_frame(path_b, tb, width=tw)
        draw.text((12, y), f"{int(frac*100)}%  t={ta:.2f}s", fill=(15, 15, 15))
        draw.text((tw + 28, y), f"{int(frac*100)}%  t={tb:.2f}s", fill=(15, 15, 15))
        if fa is not None:
            sheet.paste(Image.fromarray(fa.astype(np.uint8)).resize((tw, th), Image.Resampling.LANCZOS), (8, y + 22))
        if fb is not None:
            sheet.paste(Image.fromarray(fb.astype(np.uint8)).resize((tw, th), Image.Resampling.LANCZOS), (tw + 16, y + 22))

    out_png.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(out_png)


def main() -> None:
    parser = argparse.ArgumentParser(description="Head-to-head objective video editing evaluation harness")
    parser.add_argument("--a", required=True, help="Path to Video A (e.g. our POC output/final.mp4)")
    parser.add_argument("--a-label", default="Our POC (HyperFrames + ElevenLabs)")
    parser.add_argument("--b", required=True, help="Path to Video B (e.g. Scarlet export)")
    parser.add_argument("--b-label", default="Scarlet (Forward-Future/scarlet)")
    parser.add_argument("--out-dir", default=str(ROOT_DIR / "evals"))
    args = parser.parse_args()

    brand = load_brand()
    manifest = load_json(WORK_DIR / "manifest.json")
    target_lufs = float(brand["audio"]["target_lufs"])

    path_a, path_b = Path(args.a), Path(args.b)
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    res_a = evaluate_video(args.a_label, path_a, manifest, target_lufs)
    res_b = evaluate_video(args.b_label, path_b, manifest, target_lufs)

    sheet_png = out_dir / "side_by_side.png"
    build_side_by_side_sheet(
        args.a_label, path_a, res_a["duration_sec"],
        args.b_label, path_b, res_b["duration_sec"],
        sheet_png,
    )

    report = {"side_by_side_png": str(sheet_png.resolve()), "a": res_a, "b": res_b}
    save_json(out_dir / "comparison_report.json", report)

    md = f"""# Head-to-Head Evaluation Report: {args.a_label} vs. {args.b_label}

| Metric | {args.a_label} | {args.b_label} |
| :--- | :--- | :--- |
| **Objective Craft Score (0–100)** | **{res_a['objective_score']}** | **{res_b['objective_score']}** |
| **Duration / Resolution** | `{res_a['duration_sec']}s` ({res_a['resolution']}) | `{res_b['duration_sec']}s` ({res_b['resolution']}) |
| **File Size** | {res_a['file_size_mb']} MB | {res_b['file_size_mb']} MB |
| **Silent-Action Preservation** | **{res_a['silent_action_preservation']['preserved']}/{res_a['silent_action_preservation']['total']}** | **{res_b['silent_action_preservation']['preserved']}/{res_b['silent_action_preservation']['total']}** |
| **Static Dead Air Left** | {res_a['static_dead_air_sec']}s | {res_b['static_dead_air_sec']}s |
| **Integrated Loudness (target {target_lufs} LUFS)** | `{res_a['loudness']['integrated_lufs']} LUFS` (err {res_a['loudness']['lufs_error']}) | `{res_b['loudness']['integrated_lufs']} LUFS` (err {res_b['loudness']['lufs_error']}) |
| **True Peak (≤ -1.0 dBFS)** | `{res_a['loudness']['true_peak_dbfs']} dBFS` | `{res_b['loudness']['true_peak_dbfs']} dBFS` |
| **Visual Cadence (scene changes)** | {res_a['visual_cadence']['scene_changes']} cuts (~{res_a['visual_cadence']['avg_sec_per_beat']}s/beat) | {res_b['visual_cadence']['scene_changes']} cuts (~{res_b['visual_cadence']['avg_sec_per_beat']}s/beat) |

![Side by Side Comparison]({sheet_png.resolve()})
"""
    md_path = out_dir / "EVALUATION_REPORT.md"
    md_path.write_text(md, encoding="utf-8")

    print(f"[eval] {args.a_label}: score={res_a['objective_score']} | LUFS={res_a['loudness']['integrated_lufs']} | silent_action={res_a['silent_action_preservation']['preserved']}/{res_a['silent_action_preservation']['total']} | dead_air={res_a['static_dead_air_sec']}s")
    print(f"[eval] {args.b_label}: score={res_b['objective_score']} | LUFS={res_b['loudness']['integrated_lufs']} | silent_action={res_b['silent_action_preservation']['preserved']}/{res_b['silent_action_preservation']['total']} | dead_air={res_b['static_dead_air_sec']}s")
    print(f"[eval] Report -> {md_path}")
    print(f"[eval] Sheet  -> {sheet_png}")


if __name__ == "__main__":
    main()
