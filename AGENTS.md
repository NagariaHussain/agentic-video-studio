# Agentic Screencast Studio — Agent Instructions

See `CLAUDE.md` and `.agents/skills/*/SKILL.md` for full pipeline rules.

Quick command sequence once raw footage is in `input/`:
1. `uv run python scripts/ingest.py` (probes media + classifies every silence as `SILENT_ACTION` vs `DEAD_AIR`)
2. `uv run python scripts/transcribe.py` (ElevenLabs Scribe cached word-level ASR -> `work/takes_packed.md`)
3. Author `work/edl.json` (inspecting all `work/silent_actions/*.png` before cutting!)
4. `uv run python scripts/audio_enhance.py` (ElevenLabs Audio Isolation + SFX + two-pass −14 LUFS loudnorm)
5. `uv run python scripts/render_graphics.py` (HyperFrames intro, full-screen explainers, transparent WebM/ProRes alpha overlays)
6. `uv run python scripts/assemble.py` (FFmpeg multi-layout render: `talking_head`, `pip`, `screen_only`, `split`, speed-ramps, overlays, SFX, captions)
7. `uv run python scripts/export_xml.py` (FCPXML 1.13 + Premiere xmeml v5)
8. `uv run python scripts/verify_edit.py` (duration, `ebur128`, silent-action guard, cut-boundary filmstrip+waveform PNGs)
9. `uv run python scripts/thumbnails.py` (sharp candidate sheet + 1280×720 thumbnail + 200px mobile safe-zone QA)

## Composition & Framing Notes
- **PiP Eyeline / Lead Room:** Always check which direction the speaker looks toward their screen in the camera track and place the PiP card on the side so their gaze leads **inward toward the UI**, never off the outer edge of the frame (e.g., if the speaker looks right toward their monitor, place the PiP on the **bottom-left**). See `.agents/skills/editing-storytelling/SKILL.md` for additional editing craft rules.
