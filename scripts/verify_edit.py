#!/usr/bin/env python3
"""Measured QC Verification Gate (inspired by video-use & fcpxml-roughcut).

Checks:
  1. ffprobe duration vs expected EDL duration.
  2. ebur128 integrated loudness & true peak against brand.json targets.
  3. Visual-Activity Silence Guard: verifies NO SILENT_ACTION screen demo was accidentally dropped!
  4. Renders boundary filmstrip + audio waveform PNGs (+/- 1.5s around every edit boundary)
     into work/qc/ so an agent or human can visually verify every cut.
"""

from __future__ import annotations

import argparse
from pathlib import Path
from typing import Any

from PIL import Image, ImageDraw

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


def render_boundary_qc(video_path: Path, cut_sec: float, label: str, out_png: Path) -> None:
    """Render a 6-frame filmstrip + synchronized audio waveform covering [cut-1.5s, cut+1.5s]."""
    win_start = max(0.0, cut_sec - 1.5)
    win_dur = 3.0
    tmp_strip = WORK_DIR / "qc" / f"_tmp_strip_{label}.png"
    tmp_wave = WORK_DIR / "qc" / f"_tmp_wave_{label}.png"

    # 6 frames across 3s (fps=2) tiled 6x1
    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            f"{win_start:.3f}",
            "-t",
            f"{win_dur:.3f}",
            "-i",
            str(video_path),
            "-vf",
            "fps=2,scale=240:135,tile=6x1",
            "-frames:v",
            "1",
            str(tmp_strip),
        ],
        check=False,
    )
    # Matching 3s waveform (1440x110)
    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            f"{win_start:.3f}",
            "-t",
            f"{win_dur:.3f}",
            "-i",
            str(video_path),
            "-filter_complex",
            "showwavespic=s=1440x110:colors=#38BDF8|#A78BFA:split_channels=0",
            "-frames:v",
            "1",
            str(tmp_wave),
        ],
        check=False,
    )

    canvas = Image.new("RGB", (1440, 280), (11, 15, 25))
    draw = ImageDraw.Draw(canvas)
    draw.text((12, 8), f"QC BOUNDARY: {label} @ t={cut_sec:.2f}s (window {win_start:.2f}s .. {win_start+win_dur:.2f}s)", fill=(248, 250, 252))

    if tmp_strip.exists():
        with Image.open(tmp_strip) as st_im:
            canvas.paste(st_im.convert("RGB"), (0, 32))
        tmp_strip.unlink(missing_ok=True)

    if tmp_wave.exists():
        with Image.open(tmp_wave) as wv_im:
            canvas.paste(wv_im.convert("RGB"), (0, 170))
        tmp_wave.unlink(missing_ok=True)

    # Vertical red marker right at exact cut point
    cut_x = int(round(((cut_sec - win_start) / win_dur) * 1440))
    draw.line([(cut_x, 32), (cut_x, 280)], fill=(244, 63, 94), width=3)
    canvas.save(out_png)


def check_silent_actions_preserved(manifest: dict[str, Any], edl: dict[str, Any]) -> list[dict[str, Any]]:
    """Flag any SILENT_ACTION interval that was dropped without explicit opt-out."""
    cuts = edl.get("cuts", [])
    dropped: list[dict[str, Any]] = []
    for s in manifest.get("silences", []):
        if s.get("classification") != "SILENT_ACTION":
            continue
        st, en = float(s["start"]), float(s["end"])
        dur = max(0.01, en - st)
        covered = 0.0
        for c in cuts:
            ov = max(0.0, min(en, float(c["end"])) - max(st, float(c["start"])))
            covered += ov
        coverage_ratio = covered / dur
        explicitly_allowed = s["id"] in (edl.get("allow_drop_silent_actions") or [])
        if coverage_ratio < 0.65 and not explicitly_allowed:
            dropped.append(
                {
                    "id": s["id"],
                    "start": st,
                    "end": en,
                    "motion_score": s.get("motion_score"),
                    "coverage_ratio": round(coverage_ratio, 3),
                    "preview_strip": s.get("preview_strip"),
                }
            )
    return dropped


def main() -> None:
    parser = argparse.ArgumentParser(description="Run measured QC verification on output/final.mp4")
    parser.add_argument("--video", default=str(OUTPUT_DIR / "final.mp4"))
    parser.add_argument("--edl", default=str(WORK_DIR / "edl.json"))
    args = parser.parse_args()

    ensure_dirs()
    brand = load_brand()
    manifest = load_json(WORK_DIR / "manifest.json")
    edl = load_json(Path(args.edl))
    timeline_map = load_json(WORK_DIR / "timeline_map.json")
    video_path = Path(args.video)

    info = ffprobe_info(video_path)
    loudness = measure_loudness(video_path)

    expected_dur = float(timeline_map["expected_duration"])
    dur_delta = abs(info["duration"] - expected_dur)
    target_lufs = float(brand["audio"]["target_lufs"])
    lufs_delta = abs(loudness["integrated_lufs"] - target_lufs)
    tp_ok = loudness["true_peak_dbfs"] <= float(brand["audio"]["target_tp"]) + 0.5

    dropped_silent_actions = check_silent_actions_preserved(manifest, edl)

    # Render boundary filmstrips + waveforms at every transition
    qc_dir = WORK_DIR / "qc"
    qc_dir.mkdir(parents=True, exist_ok=True)
    boundary_images: list[str] = []
    entries = timeline_map.get("entries", [])
    for idx in range(1, len(entries)):
        t_cut = float(entries[idx]["output_start"])
        label = f"{idx:02d}_{entries[idx-1]['id']}_to_{entries[idx]['id']}"
        out_png = qc_dir / f"boundary_{label}.png"
        render_boundary_qc(video_path, t_cut, label, out_png)
        boundary_images.append(str(out_png.resolve()))

    checks = {
        "duration_match": {"pass": dur_delta <= 0.25, "expected": expected_dur, "actual": info["duration"], "delta_sec": round(dur_delta, 4)},
        "loudness_target": {
            "pass": lufs_delta <= 2.5 and tp_ok,
            "target_lufs": target_lufs,
            "measured_lufs": loudness["integrated_lufs"],
            "true_peak_dbfs": loudness["true_peak_dbfs"],
        },
        "silent_action_guard": {
            "pass": len(dropped_silent_actions) == 0,
            "dropped_silent_actions": dropped_silent_actions,
        },
    }

    overall_pass = all(c["pass"] for c in checks.values())
    report = {
        "overall_status": "PASS" if overall_pass else "WARN",
        "video": str(video_path.resolve()),
        "checks": checks,
        "boundary_filmstrips": boundary_images,
    }
    report_path = qc_dir / "qc_report.json"
    save_json(report_path, report)

    print(f"[verify] Overall QC Status: {report['overall_status']}")
    print(f"[verify] Duration: actual={info['duration']:.2f}s vs expected={expected_dur:.2f}s (delta {dur_delta:.3f}s)")
    print(f"[verify] Loudness: {loudness['integrated_lufs']:.1f} LUFS (target {target_lufs:.1f}) | TP {loudness['true_peak_dbfs']:.1f} dBFS")
    print(f"[verify] Silent-Action Screen Guard: {'OK (all screen demos preserved)' if not dropped_silent_actions else f'WARN: {len(dropped_silent_actions)} SILENT_ACTION window(s) dropped!'}")
    print(f"[verify] Boundary filmstrips generated: {len(boundary_images)} -> {qc_dir}")


if __name__ == "__main__":
    main()
