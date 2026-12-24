"""Shared utilities, paths, brand config, and subprocess helpers."""

from __future__ import annotations

import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path
from typing import Any

from dotenv import load_dotenv

ROOT_DIR = Path(__file__).resolve().parent.parent
INPUT_DIR = ROOT_DIR / "input"
WORK_DIR = ROOT_DIR / "work"
OUTPUT_DIR = ROOT_DIR / "output"
GRAPHICS_DIR = ROOT_DIR / "graphics"
BRAND_PATH = ROOT_DIR / "brand.json"

load_dotenv(ROOT_DIR / ".env")


def ensure_dirs() -> None:
    for d in (INPUT_DIR, WORK_DIR, OUTPUT_DIR, WORK_DIR / "sfx", WORK_DIR / "graphics", WORK_DIR / "qc", WORK_DIR / "thumbs"):
        d.mkdir(parents=True, exist_ok=True)


def load_brand() -> dict[str, Any]:
    with BRAND_PATH.open("r", encoding="utf-8") as f:
        return json.load(f)


def load_json(path: Path) -> Any:
    with path.open("r", encoding="utf-8") as f:
        return json.load(f)


def save_json(path: Path, data: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8") as f:
        json.dump(data, f, indent=2, ensure_ascii=False)


def sha256_file(path: Path, chunk_size: int = 1024 * 1024) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            chunk = f.read(chunk_size)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def ensure_hyperframes_env() -> dict[str, str]:
    """Ensure HYPERFRAMES_CACHE_DIR points to a private 0700 directory."""
    env = os.environ.copy()
    cache_dir = Path(env.get("HYPERFRAMES_CACHE_DIR") or f"/tmp/hf-cache-{os.getuid()}")
    cache_dir.mkdir(parents=True, exist_ok=True)
    try:
        os.chmod(cache_dir, 0o700)
    except OSError:
        pass
    env["HYPERFRAMES_CACHE_DIR"] = str(cache_dir)
    return env


def run_cmd(
    cmd: list[str],
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
    capture: bool = True,
    check: bool = True,
) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run(
        cmd,
        cwd=str(cwd or ROOT_DIR),
        env=env,
        text=True,
        stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.PIPE if capture else None,
    )
    if check and proc.returncode != 0:
        sys.stderr.write(f"\n[ERROR] Command failed ({proc.returncode}): {' '.join(cmd)}\n")
        if proc.stdout:
            sys.stderr.write(f"STDOUT:\n{proc.stdout[-2000:]}\n")
        if proc.stderr:
            sys.stderr.write(f"STDERR:\n{proc.stderr[-2000:]}\n")
        raise RuntimeError(f"Command failed: {' '.join(cmd)}")
    return proc


def ffprobe_info(media_path: Path) -> dict[str, Any]:
    proc = run_cmd(
        [
            "ffprobe",
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            str(media_path),
        ]
    )
    raw = json.loads(proc.stdout)
    video_stream = next((s for s in raw.get("streams", []) if s.get("codec_type") == "video"), None)
    audio_stream = next((s for s in raw.get("streams", []) if s.get("codec_type") == "audio"), None)

    fps = 30.0
    if video_stream:
        rate_str = video_stream.get("avg_frame_rate") or video_stream.get("r_frame_rate") or "30/1"
        if "/" in rate_str:
            num, den = rate_str.split("/", 1)
            fps = float(num) / float(den) if float(den) != 0 else 30.0
        else:
            fps = float(rate_str)

    duration = float(raw.get("format", {}).get("duration") or 0.0)
    if duration == 0.0 and video_stream and video_stream.get("duration"):
        duration = float(video_stream["duration"])

    return {
        "path": str(media_path.resolve()),
        "filename": media_path.name,
        "duration": round(duration, 4),
        "has_video": video_stream is not None,
        "has_audio": audio_stream is not None,
        "width": int(video_stream["width"]) if video_stream else 0,
        "height": int(video_stream["height"]) if video_stream else 0,
        "fps": round(fps, 3),
        "video_codec": video_stream.get("codec_name") if video_stream else None,
        "audio_codec": audio_stream.get("codec_name") if audio_stream else None,
        "audio_sample_rate": int(audio_stream["sample_rate"]) if audio_stream and audio_stream.get("sample_rate") else 48000,
    }


def measure_loudness(media_path: Path) -> dict[str, float]:
    """Measure integrated LUFS, LRA, and True Peak using FFmpeg ebur128."""
    proc = run_cmd(
        [
            "ffmpeg",
            "-hide_banner",
            "-nostats",
            "-i",
            str(media_path),
            "-filter_complex",
            "ebur128=peak=true",
            "-f",
            "null",
            "-",
        ]
    )
    stderr = proc.stderr
    metrics: dict[str, float] = {"integrated_lufs": -99.0, "lra_lu": 0.0, "true_peak_dbfs": -99.0}
    in_summary = False
    for line in stderr.splitlines():
        if "Summary:" in line:
            in_summary = True
            continue
        if not in_summary:
            continue
        s = line.strip()
        if s.startswith("I:") and "LUFS" in s:
            try:
                metrics["integrated_lufs"] = float(s.split()[1])
            except ValueError:
                pass
        elif s.startswith("LRA:") and "LU" in s:
            try:
                metrics["lra_lu"] = float(s.split()[1])
            except ValueError:
                pass
        elif s.startswith("Peak:") and "dBFS" in s:
            try:
                metrics["true_peak_dbfs"] = float(s.split()[1])
            except ValueError:
                pass
    return metrics
