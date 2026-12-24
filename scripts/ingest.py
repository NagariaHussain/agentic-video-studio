#!/usr/bin/env python3
"""Ingest raw screencast / talking-head footage, probe metadata, detect silences, and extract WAV."""

from __future__ import annotations

import argparse
import re
from pathlib import Path
from typing import Any

import numpy as np
from PIL import Image, ImageDraw

from common import INPUT_DIR, WORK_DIR, ensure_dirs, ffprobe_info, run_cmd, save_json, sha256_file

VIDEO_EXTS = {".mp4", ".mov", ".mkv", ".webm", ".m4v"}


def discover_inputs(
    cam_arg: str | None,
    screen_arg: str | None,
    primary_arg: str | None,
) -> dict[str, Any]:
    if cam_arg and screen_arg:
        return {
            "mode": "dual",
            "cam": Path(cam_arg).resolve(),
            "screen": Path(screen_arg).resolve(),
            "primary": Path(cam_arg).resolve(),
        }
    if primary_arg:
        p = Path(primary_arg).resolve()
        return {"mode": "single", "cam": p, "screen": None, "primary": p}

    videos = sorted(
        [p for p in INPUT_DIR.iterdir() if p.is_file() and p.suffix.lower() in VIDEO_EXTS],
        key=lambda p: p.name.lower(),
    )
    if not videos:
        raise FileNotFoundError(
            f"No video files found in {INPUT_DIR}. Drop raw footage into input/ or run `npm run demo:footage`."
        )

    cam_candidates = [p for p in videos if any(k in p.stem.lower() for k in ("cam", "face", "head", "speaker", "a-roll", "aroll"))]
    screen_candidates = [p for p in videos if any(k in p.stem.lower() for k in ("screen", "desktop", "display", "capture", "slides"))]

    if cam_candidates and screen_candidates:
        cam = cam_candidates[0]
        screen = screen_candidates[0]
        return {"mode": "dual", "cam": cam, "screen": screen, "primary": cam}

    if len(videos) == 2:
        # Heuristic: whichever has audio (or first alphabetically) is cam, other is screen
        info0, info1 = ffprobe_info(videos[0]), ffprobe_info(videos[1])
        if info1["has_audio"] and not info0["has_audio"]:
            cam, screen = videos[1], videos[0]
        else:
            cam, screen = videos[0], videos[1]
        return {"mode": "dual", "cam": cam, "screen": screen, "primary": cam}

    p = videos[0]
    return {"mode": "single", "cam": p, "screen": None, "primary": p}


def detect_silences(wav_path: Path, noise_db: float = -35.0, min_duration: float = 0.6) -> list[dict[str, float]]:
    proc = run_cmd(
        [
            "ffmpeg",
            "-hide_banner",
            "-i",
            str(wav_path),
            "-af",
            f"silencedetect=noise={noise_db}dB:d={min_duration}",
            "-f",
            "null",
            "-",
        ]
    )
    silences: list[dict[str, float]] = []
    current_start: float | None = None
    for line in proc.stderr.splitlines():
        m_start = re.search(r"silence_start:\s*([0-9.]+)", line)
        if m_start:
            current_start = float(m_start.group(1))
            continue
        m_end = re.search(r"silence_end:\s*([0-9.]+)\s*\|\s*silence_duration:\s*([0-9.]+)", line)
        if m_end:
            end_val = float(m_end.group(1))
            dur_val = float(m_end.group(2))
            start_val = current_start if current_start is not None else max(0.0, end_val - dur_val)
            silences.append({"start": round(start_val, 3), "end": round(end_val, 3), "duration": round(dur_val, 3)})
            current_start = None
    return silences


def sample_frame_rgb(video_path: Path, timestamp: float, width: int = 320) -> np.ndarray | None:
    """Grab a single downscaled RGB frame at timestamp for fast motion analysis."""
    tmp = WORK_DIR / "_probe_frame.png"
    proc = run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            f"{max(0.0, timestamp):.3f}",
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


def classify_silences_with_visual_motion(
    video_path: Path,
    silences: list[dict[str, float]],
    motion_threshold: float = 0.012,
) -> list[dict[str, Any]]:
    """Classify each silence interval as DEAD_AIR vs SILENT_ACTION using screen/video pixel diff.

    Prevents audio-only editing from accidentally cutting moments where the creator is typing,
    scrolling, clicking, or demonstrating something silently on screen.
    """
    strip_dir = WORK_DIR / "silent_actions"
    strip_dir.mkdir(parents=True, exist_ok=True)
    enriched: list[dict[str, Any]] = []

    for idx, s in enumerate(silences, 1):
        st, en, dur = s["start"], s["end"], s["duration"]
        # Sample 3 to 6 timestamps across the silence interval
        n_samples = max(3, min(6, int(dur * 2) + 2))
        times = [st + (en - st) * i / (n_samples - 1) for i in range(n_samples)]
        frames: list[tuple[float, np.ndarray]] = []
        for t in times:
            arr = sample_frame_rgb(video_path, t, width=320)
            if arr is not None:
                frames.append((t, arr))

        changed_ratios: list[float] = []
        mean_diffs: list[float] = []
        for i in range(1, len(frames)):
            diff = np.abs(frames[i][1] - frames[i - 1][1]).mean(axis=2)  # 0..255
            changed_ratios.append(float((diff > 10.0).mean()))
            mean_diffs.append(float(diff.mean() / 255.0))

        # Also compare first vs last frame to catch gradual typing / slow UI changes
        if len(frames) >= 2:
            total_diff = np.abs(frames[-1][1] - frames[0][1]).mean(axis=2)
            end_to_end_changed = float((total_diff > 10.0).mean())
        else:
            end_to_end_changed = 0.0

        peak_changed = max(changed_ratios, default=0.0)
        motion_score = round(max(peak_changed, end_to_end_changed), 4)
        mean_delta = round(max(mean_diffs, default=0.0), 4)

        is_action = motion_score >= motion_threshold
        classification = "SILENT_ACTION" if is_action else "DEAD_AIR"
        strip_path: str | None = None

        if is_action and frames:
            # Build a 3-panel (start / mid / end) visual contact strip so the agent can inspect it
            picks = [frames[0], frames[len(frames) // 2], frames[-1]]
            h, w, _ = picks[0][1].shape
            strip = Image.new("RGB", (w * len(picks), h + 26), (11, 15, 25))
            draw = ImageDraw.Draw(strip)
            for p_idx, (ts, arr) in enumerate(picks):
                tile = Image.fromarray(arr.astype(np.uint8))
                strip.paste(tile, (p_idx * w, 26))
                draw.text((p_idx * w + 8, 6), f"t={ts:.2f}s", fill=(56, 189, 248))
            out_png = strip_dir / f"action_{idx:02d}_{st:.2f}s-{en:.2f}s.png"
            strip.save(out_png)
            strip_path = str(out_png.resolve())

        enriched.append(
            {
                "id": f"silence_{idx:02d}",
                "start": st,
                "end": en,
                "duration": dur,
                "classification": classification,
                "motion_score": motion_score,
                "mean_delta": mean_delta,
                "recommended_action": "keep_or_speedramp" if is_action else "safe_to_cut",
                "preview_strip": strip_path,
            }
        )
    return enriched


def main() -> None:
    parser = argparse.ArgumentParser(description="Ingest raw footage and build work/manifest.json")
    parser.add_argument("--cam", help="Talking-head camera video path")
    parser.add_argument("--screen", help="Screen recording video path")
    parser.add_argument("--primary", help="Single pre-composited screencast video path")
    parser.add_argument("--silence-db", type=float, default=-35.0, help="Silence detection threshold in dB")
    parser.add_argument("--silence-min", type=float, default=0.6, help="Minimum silence duration in seconds")
    parser.add_argument(
        "--motion-threshold",
        type=float,
        default=0.012,
        help="Fraction of changed pixels during silence to classify as SILENT_ACTION (default 0.012 = 1.2%% of screen)",
    )
    args = parser.parse_args()

    ensure_dirs()
    sources = discover_inputs(args.cam, args.screen, args.primary)

    cam_info = ffprobe_info(sources["cam"])
    screen_info = ffprobe_info(sources["screen"]) if sources["screen"] else None

    audio_source = sources["cam"] if cam_info["has_audio"] else (sources["screen"] if screen_info and screen_info["has_audio"] else None)
    visual_motion_source = sources["screen"] if sources["screen"] else sources["cam"]
    raw_wav = WORK_DIR / "audio_raw.wav"
    silences: list[dict[str, Any]] = []

    if audio_source:
        run_cmd(
            [
                "ffmpeg",
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                str(audio_source),
                "-vn",
                "-acodec",
                "pcm_s16le",
                "-ar",
                "48000",
                "-ac",
                "2",
                str(raw_wav),
            ]
        )
        raw_silences = detect_silences(raw_wav, noise_db=args.silence_db, min_duration=args.silence_min)
        silences = classify_silences_with_visual_motion(
            visual_motion_source,
            raw_silences,
            motion_threshold=args.motion_threshold,
        )

    silent_actions = [s for s in silences if s["classification"] == "SILENT_ACTION"]
    dead_airs = [s for s in silences if s["classification"] == "DEAD_AIR"]

    manifest = {
        "mode": sources["mode"],
        "cam": cam_info,
        "screen": screen_info,
        "audio_source": str(audio_source) if audio_source else None,
        "visual_motion_source": str(visual_motion_source),
        "audio_raw_wav": str(raw_wav.resolve()) if raw_wav.exists() else None,
        "audio_sha256": sha256_file(raw_wav) if raw_wav.exists() else None,
        "silences": silences,
    }
    manifest_path = WORK_DIR / "manifest.json"
    save_json(manifest_path, manifest)

    print(f"[ingest] Mode: {manifest['mode']}")
    print(f"[ingest] Cam/Primary: {cam_info['filename']} ({cam_info['width']}x{cam_info['height']} @ {cam_info['fps']}fps, {cam_info['duration']}s)")
    if screen_info:
        print(f"[ingest] Screen:      {screen_info['filename']} ({screen_info['width']}x{screen_info['height']} @ {screen_info['fps']}fps, {screen_info['duration']}s)")
    print(
        f"[ingest] Silences (> {args.silence_min}s): {len(silences)} total "
        f"| {len(silent_actions)} SILENT_ACTION (protected screen activity) "
        f"| {len(dead_airs)} DEAD_AIR (safe to cut)"
    )
    print(f"[ingest] Wrote {manifest_path}")


if __name__ == "__main__":
    main()
