#!/usr/bin/env python3
"""Word-level transcription via ElevenLabs Scribe (cached), with offline/fallback support.

Outputs:
  - work/transcript_raw.json  (raw API or imported response, cached by audio sha256)
  - work/words.json           (normalized word-level list: [{word, start, end, speaker, type}])
  - work/takes_packed.md      (compact phrase view ~1/10th token size for agent editorial review)
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
from typing import Any

import requests

from common import WORK_DIR, ensure_dirs, load_json, save_json

SCRIBE_URL = "https://api.elevenlabs.io/v1/speech-to-text"


def transcribe_elevenlabs(audio_path: Path, api_key: str, model_id: str, language_code: str | None) -> dict[str, Any]:
    headers = {"xi-api-key": api_key}
    data: dict[str, Any] = {
        "model_id": model_id,
        "tag_audio_events": "true",
        "diarize": "true",
        "timestamps_granularity": "word",
    }
    if language_code:
        data["language_code"] = language_code

    print(f"[transcribe] Calling ElevenLabs Scribe ({model_id}) on {audio_path.name}...")
    with audio_path.open("rb") as f:
        resp = requests.post(
            SCRIBE_URL,
            headers=headers,
            data=data,
            files={"file": (audio_path.name, f, "audio/wav")},
            timeout=600,
        )
    if resp.status_code != 200:
        raise RuntimeError(f"ElevenLabs Scribe failed ({resp.status_code}): {resp.text[:800]}")
    return resp.json()


def normalize_words(raw: dict[str, Any]) -> list[dict[str, Any]]:
    words_out: list[dict[str, Any]] = []
    for item in raw.get("words", []):
        item_type = item.get("type", "word")
        text = str(item.get("text") or item.get("word") or "").strip()
        if not text:
            continue
        if item_type == "spacing":
            continue
        words_out.append(
            {
                "word": text,
                "start": round(float(item.get("start", 0.0)), 3),
                "end": round(float(item.get("end", item.get("start", 0.0))), 3),
                "speaker": str(item.get("speaker_id") or item.get("speaker") or "S0"),
                "type": item_type,
            }
        )
    return words_out


def build_offline_fallback(manifest: dict[str, Any]) -> dict[str, Any]:
    """Build deterministic speech segments from detected silences when no API key is configured."""
    total_dur = float(manifest["cam"]["duration"])
    silences = sorted(manifest.get("silences", []), key=lambda s: s["start"])
    segments: list[tuple[float, float]] = []
    cursor = 0.0
    for s in silences:
        if s["start"] - cursor >= 0.25:
            segments.append((cursor, s["start"]))
        cursor = max(cursor, s["end"])
    if total_dur - cursor >= 0.25:
        segments.append((cursor, total_dur))
    if not segments:
        segments = [(0.0, total_dur)]

    words: list[dict[str, Any]] = []
    for idx, (st, en) in enumerate(segments, 1):
        words.append(
            {
                "text": f"[speech_segment_{idx}]",
                "start": round(st, 3),
                "end": round(en, 3),
                "speaker_id": "S0",
                "type": "word",
            }
        )
    return {
        "provider": "offline_silence_fallback",
        "text": " ".join(w["text"] for w in words),
        "words": words,
    }


def pack_phrases(
    words: list[dict[str, Any]],
    silences: list[dict[str, Any]] | None = None,
    gap_threshold: float = 0.45,
    max_words: int = 16,
) -> str:
    """Pack word-level JSON + visual-motion silence tags into a chronological phrase view.

    Interleaves [SILENT_ACTION] (protected screen activity) and [DEAD_AIR] markers directly
    between spoken lines so the editing agent NEVER accidentally cuts silent on-screen demos.
    """
    lines: list[str] = [
        "# Packed Transcript + Visual Activity Timeline",
        "",
        "Format: `[start_sec-end_sec] SPEAKER phrase`",
        "Visual-Motion Silence Tags:",
        "- `[SILENT_ACTION ...]` = Screen IS changing while silent (typing, clicking, scrolling). **DO NOT CUT** without inspecting the preview strip — keep at 1.0x or speed-ramp (`speed: 1.5`–`2.0`).",
        "- `[DEAD_AIR ...]` = Screen is static while silent. Safe to trim.",
        "",
    ]
    events: list[tuple[float, str]] = []

    if words:
        buf: list[dict[str, Any]] = []

        def flush() -> None:
            if not buf:
                return
            st = buf[0]["start"]
            en = buf[-1]["end"]
            spk = buf[0]["speaker"]
            txt = " ".join(w["word"] for w in buf)
            events.append((st, f"[{st:06.2f}-{en:06.2f}] {spk} {txt}"))
            buf.clear()

        for w in words:
            if buf:
                gap = w["start"] - buf[-1]["end"]
                speaker_changed = w["speaker"] != buf[-1]["speaker"]
                ended_sentence = buf[-1]["word"].endswith((".", "?", "!"))
                if gap >= gap_threshold or speaker_changed or len(buf) >= max_words or ended_sentence:
                    flush()
            buf.append(w)
        flush()

    for s in silences or []:
        st = float(s["start"])
        en = float(s["end"])
        cls = s.get("classification", "DEAD_AIR")
        score = float(s.get("motion_score", 0.0))
        if cls == "SILENT_ACTION":
            strip = s.get("preview_strip") or ""
            strip_note = f" | inspect: {strip}" if strip else ""
            events.append(
                (
                    st,
                    f"[{st:06.2f}-{en:06.2f}] **[SILENT_ACTION motion={score:.3f} | KEEP or speed=1.75x{strip_note}]**",
                )
            )
        else:
            events.append(
                (st, f"[{st:06.2f}-{en:06.2f}] [DEAD_AIR motion={score:.3f} | SAFE_TO_CUT]")
            )

    events.sort(key=lambda x: x[0])
    if not events:
        lines.append("_(No speech or silences detected)_")
    else:
        lines.extend(text for _, text in events)
    return "\n".join(lines) + "\n"


def main() -> None:
    parser = argparse.ArgumentParser(description="Transcribe work/audio_raw.wav with ElevenLabs Scribe (cached)")
    parser.add_argument("--model", default=os.getenv("ELEVENLABS_SCRIBE_MODEL", "scribe_v2"))
    parser.add_argument("--language", default=None, help="Optional ISO language code (e.g. eng)")
    parser.add_argument("--import-json", help="Import an existing word-level transcript JSON instead of calling API")
    parser.add_argument("--force", action="store_true", help="Ignore cached transcript")
    args = parser.parse_args()

    ensure_dirs()
    manifest_path = WORK_DIR / "manifest.json"
    if not manifest_path.exists():
        raise FileNotFoundError("work/manifest.json missing. Run `uv run python scripts/ingest.py` first.")
    manifest = load_json(manifest_path)

    raw_out = WORK_DIR / "transcript_raw.json"
    words_out = WORK_DIR / "words.json"
    packed_out = WORK_DIR / "takes_packed.md"

    audio_sha = manifest.get("audio_sha256")
    raw_data: dict[str, Any] | None = None

    if args.import_json:
        imported = load_json(Path(args.import_json))
        imported["_audio_sha256"] = audio_sha
        imported["_provider"] = "imported"
        raw_data = imported
        print(f"[transcribe] Imported transcript from {args.import_json}")
    elif not args.force and raw_out.exists():
        cached = load_json(raw_out)
        if cached.get("_audio_sha256") == audio_sha and cached.get("words"):
            raw_data = cached
            print(f"[transcribe] Using cached transcript ({cached.get('_provider', 'cache')}, {len(cached['words'])} items)")

    if raw_data is None:
        api_key = os.getenv("ELEVENLABS_API_KEY", "").strip()
        wav_path = Path(manifest["audio_raw_wav"])
        if api_key:
            raw_data = transcribe_elevenlabs(wav_path, api_key, args.model, args.language)
            raw_data["_provider"] = f"elevenlabs:{args.model}"
        else:
            print("[transcribe] ELEVENLABS_API_KEY not set — using offline silence-segment fallback.")
            raw_data = build_offline_fallback(manifest)
            raw_data["_provider"] = "offline_silence_fallback"
        raw_data["_audio_sha256"] = audio_sha

    save_json(raw_out, raw_data)
    words = normalize_words(raw_data)
    save_json(words_out, words)
    packed_out.write_text(pack_phrases(words, silences=manifest.get("silences", [])), encoding="utf-8")

    print(f"[transcribe] Words: {len(words)} -> {words_out}")
    print(f"[transcribe] Packed view -> {packed_out}")


if __name__ == "__main__":
    main()
