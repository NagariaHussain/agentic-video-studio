---
name: elevenlabs-audio
description: ElevenLabs Scribe word-level transcription, Audio Isolation voice cleanup, SFX generation, and EBU R128 loudness mastering (-14 LUFS) for screencasts and talking-head tutorials.
---

# ElevenLabs Audio & Transcription Skill

## Endpoints & Caching
- **Transcription (`scripts/transcribe.py`):** `POST https://api.elevenlabs.io/v1/speech-to-text` (`scribe_v2` / `scribe_v3`, `diarize=true`, `tag_audio_events=true`, `timestamps_granularity=word`). Cached by SHA-256 of `work/audio_raw.wav` in `work/transcript_raw.json`.
- **Voice Isolation (`scripts/audio_enhance.py`):** `POST https://api.elevenlabs.io/v1/audio-isolation`. Strips fan noise, keyboard clicks, and room echo while preserving speech clarity. Cached in `work/audio_isolated.wav`.
- **SFX Generation (`scripts/audio_enhance.py`):** `POST https://api.elevenlabs.io/v1/sound-generation`. Reads all `sfx` prompts from `work/edl.json` (intro whooshes, explainer transitions, subtle UI pops) and caches WAVs in `work/sfx/`.

## Mastering & Verification Rules
1. Always master dialogue with **two-pass FFmpeg `loudnorm`** targeting `-14.0 LUFS` and `-1.0 dBTP` (configured in `brand.json`).
2. Always verify final loudness independently with `ebur128` (`scripts/verify_edit.py`).
3. Keep SFX subtle (`sfx_gain_db: -12.0` dB relative to dialogue) so transitions add energy without overpowering voice.
4. Always apply `30ms` audio edge fades at cut boundaries to eliminate digital clicks/pops.
5. Pass `--local` to `scripts/audio_enhance.py` to test offline without spending API credits.
