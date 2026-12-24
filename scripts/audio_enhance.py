#!/usr/bin/env python3
"""ElevenLabs Audio Isolation, SFX generation, and two-pass FFmpeg loudnorm mastering."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
from pathlib import Path
from typing import Any

import requests

from common import (
    WORK_DIR,
    ensure_dirs,
    load_brand,
    load_json,
    measure_loudness,
    run_cmd,
    save_json,
)

ISOLATION_URL = "https://api.elevenlabs.io/v1/audio-isolation"
SFX_URL = "https://api.elevenlabs.io/v1/sound-generation"


def slugify(text: str) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")[:48]
    digest = hashlib.sha1(text.encode("utf-8")).hexdigest()[:8]
    return f"{slug or 'sfx'}-{digest}"


def isolate_elevenlabs(input_wav: Path, output_wav: Path, api_key: str) -> None:
    tmp_mp3 = WORK_DIR / "audio_isolated_raw.mp3"
    print(f"[audio] Calling ElevenLabs Audio Isolation on {input_wav.name}...")
    with input_wav.open("rb") as f:
        resp = requests.post(
            ISOLATION_URL,
            headers={"xi-api-key": api_key},
            files={"audio": (input_wav.name, f, "audio/wav")},
            timeout=600,
        )
    if resp.status_code != 200:
        raise RuntimeError(f"ElevenLabs Audio Isolation failed ({resp.status_code}): {resp.text[:600]}")
    tmp_mp3.write_bytes(resp.content)
    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            str(tmp_mp3),
            "-acodec",
            "pcm_s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
            str(output_wav),
        ]
    )


def cleanup_local_ffmpeg(input_wav: Path, output_wav: Path) -> None:
    """Gentle local speech cleanup when running without ElevenLabs API key."""
    print("[audio] Running local FFmpeg speech cleanup (highpass + gentle denoise + gentle compression)...")
    af = "highpass=f=75,afftdn=nf=-26:tn=1,acompressor=threshold=-20dB:ratio=2.5:attack=10:release=120:makeup=2"
    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            str(input_wav),
            "-af",
            af,
            "-acodec",
            "pcm_s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
            str(output_wav),
        ]
    )


def two_pass_loudnorm(input_wav: Path, output_wav: Path, target_lufs: float, target_tp: float, target_lra: float) -> dict[str, float]:
    """Deterministic two-pass EBU R128 loudness normalization."""
    pass1 = run_cmd(
        [
            "ffmpeg",
            "-hide_banner",
            "-i",
            str(input_wav),
            "-af",
            f"loudnorm=I={target_lufs}:TP={target_tp}:LRA={target_lra}:print_format=json",
            "-f",
            "null",
            "-",
        ]
    )
    m = re.search(r"\{[^{}]*\"input_i\"[^{}]*\}", pass1.stderr, re.DOTALL)
    if not m:
        # Fallback to single pass if source is silence or too short
        run_cmd(
            [
                "ffmpeg",
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                str(input_wav),
                "-af",
                f"loudnorm=I={target_lufs}:TP={target_tp}:LRA={target_lra}",
                "-acodec",
                "pcm_s16le",
                "-ar",
                "48000",
                "-ac",
                "2",
                str(output_wav),
            ]
        )
        return measure_loudness(output_wav)

    stats = json.loads(m.group(0))
    # Guard against -inf input (e.g. silent clips)
    if stats.get("input_i") in ("-inf", "inf", "nan"):
        run_cmd(["cp", str(input_wav), str(output_wav)])
        return measure_loudness(output_wav)

    af = (
        f"loudnorm=I={target_lufs}:TP={target_tp}:LRA={target_lra}:linear=true:"
        f"measured_I={stats['input_i']}:measured_LRA={stats['input_lra']}:"
        f"measured_TP={stats['input_tp']}:measured_thresh={stats['input_thresh']}:"
        f"offset={stats['target_offset']}"
    )
    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            str(input_wav),
            "-af",
            af,
            "-acodec",
            "pcm_s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
            str(output_wav),
        ]
    )
    return measure_loudness(output_wav)


def generate_sfx(prompt: str, duration_seconds: float, api_key: str) -> Path:
    sfx_dir = WORK_DIR / "sfx"
    sfx_dir.mkdir(parents=True, exist_ok=True)
    out_wav = sfx_dir / f"{slugify(f'{prompt}-{duration_seconds}')}.wav"
    if out_wav.exists():
        return out_wav

    if api_key:
        print(f"[audio] Generating ElevenLabs SFX: '{prompt}' ({duration_seconds}s)...")
        resp = requests.post(
            SFX_URL,
            headers={
                "Accept": "audio/mpeg",
                "Content-Type": "application/json",
                "xi-api-key": api_key,
            },
            json={
                "text": prompt,
                "duration_seconds": max(0.5, min(22.0, float(duration_seconds))),
                "prompt_influence": 0.4,
            },
            timeout=120,
        )
        if resp.status_code != 200:
            raise RuntimeError(f"ElevenLabs SFX failed ({resp.status_code}): {resp.text[:400]}")
        tmp_mp3 = out_wav.with_suffix(".mp3")
        tmp_mp3.write_bytes(resp.content)
        run_cmd(
            [
                "ffmpeg",
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                str(tmp_mp3),
                "-acodec",
                "pcm_s16le",
                "-ar",
                "48000",
                "-ac",
                "2",
                str(out_wav),
            ]
        )
    else:
        # Procedural clean chime/whoosh fallback so offline demos still have crisp audio cues
        dur = max(0.3, min(3.0, float(duration_seconds)))
        lower = prompt.lower()
        if any(k in lower for k in ("whoosh", "swoosh", "transition", "riser", "slide")):
            expr = f"anoisesrc=d={dur}:c=pink:a=0.18"
            af = f"bandpass=f=900:width_type=h:w=1200,afade=t=in:st=0:d={dur*0.35:.2f},afade=t=out:st={dur*0.45:.2f}:d={dur*0.55:.2f}"
        else:
            expr = f"sine=f=660:d={dur}"
            af = f"volume=0.18,afade=t=in:st=0:d=0.02,afade=t=out:st={max(0.05, dur-0.25):.2f}:d=0.25"
        print(f"[audio] Synthesizing offline placeholder SFX for '{prompt}' -> {out_wav.name}")
        run_cmd(
            [
                "ffmpeg",
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                expr,
                "-af",
                af,
                "-acodec",
                "pcm_s16le",
                "-ar",
                "48000",
                "-ac",
                "2",
                str(out_wav),
            ]
        )
    return out_wav


def collect_edl_sfx(edl_path: Path, api_key: str) -> dict[str, str]:
    if not edl_path.exists():
        return {}
    edl = load_json(edl_path)
    sfx_map: dict[str, str] = {}

    def handle(spec: Any, key: str) -> None:
        if not spec:
            return
        if isinstance(spec, str):
            prompt, dur = spec, 1.0
        else:
            prompt = spec.get("prompt")
            dur = float(spec.get("duration_seconds", 1.0))
        if prompt:
            path = generate_sfx(prompt, dur, api_key)
            sfx_map[key] = str(path.resolve())

    if edl.get("intro"):
        handle(edl["intro"].get("sfx"), "intro")
    for idx, ins in enumerate(edl.get("inserts", [])):
        handle(ins.get("sfx"), f"insert:{ins.get('id', idx)}")
    for idx, ov in enumerate(edl.get("overlays", [])):
        handle(ov.get("sfx"), f"overlay:{ov.get('id', idx)}")

    save_json(WORK_DIR / "sfx_manifest.json", sfx_map)
    return sfx_map


def main() -> None:
    parser = argparse.ArgumentParser(description="Clean dialogue via ElevenLabs Audio Isolation, generate SFX, and master loudness")
    parser.add_argument("--local", action="store_true", help="Force local FFmpeg cleanup even if ELEVENLABS_API_KEY is set")
    parser.add_argument("--force", action="store_true", help="Re-run isolation even if cached")
    parser.add_argument("--edl", default=str(WORK_DIR / "edl.json"), help="Optional EDL path to also generate SFX cues")
    args = parser.parse_args()

    ensure_dirs()
    brand = load_brand()
    manifest = load_json(WORK_DIR / "manifest.json")
    raw_wav = Path(manifest["audio_raw_wav"])
    isolated_wav = WORK_DIR / "audio_isolated.wav"
    master_wav = WORK_DIR / "audio_clean.wav"
    meta_path = WORK_DIR / "audio_meta.json"

    api_key = "" if args.local else os.getenv("ELEVENLABS_API_KEY", "").strip()
    cache_key = f"{manifest.get('audio_sha256')}:{'elevenlabs' if api_key else 'local'}"

    need_isolate = args.force or not isolated_wav.exists()
    if not need_isolate and meta_path.exists():
        prev = load_json(meta_path)
        if prev.get("cache_key") != cache_key:
            need_isolate = True

    if need_isolate:
        if api_key:
            isolate_elevenlabs(raw_wav, isolated_wav, api_key)
        else:
            cleanup_local_ffmpeg(raw_wav, isolated_wav)
    else:
        print(f"[audio] Using cached isolated audio: {isolated_wav}")

    audio_cfg = brand["audio"]
    metrics = two_pass_loudnorm(
        isolated_wav,
        master_wav,
        target_lufs=float(audio_cfg["target_lufs"]),
        target_tp=float(audio_cfg["target_tp"]),
        target_lra=float(audio_cfg["target_lra"]),
    )

    sfx_map = collect_edl_sfx(Path(args.edl), api_key)
    meta = {
        "cache_key": cache_key,
        "provider": "elevenlabs_audio_isolation" if api_key else "local_ffmpeg",
        "audio_clean_wav": str(master_wav.resolve()),
        "measured": metrics,
        "sfx": sfx_map,
    }
    save_json(meta_path, meta)
    print(
        f"[audio] Mastered {master_wav.name} | Integrated: {metrics['integrated_lufs']:.1f} LUFS | "
        f"True Peak: {metrics['true_peak_dbfs']:.1f} dBFS | SFX cues: {len(sfx_map)}"
    )


if __name__ == "__main__":
    main()
