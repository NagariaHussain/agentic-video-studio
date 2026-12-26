# Agentic Screencast Studio — Agent Instructions

This repository is an AI-agent video editing studio tailored for **screencasts + talking-head tutorials** (switching between talking head, screen + talking-head PiP, and screen-only, with HyperFrames intros/explainers/overlays, ElevenLabs transcription/isolation/SFX, NLE XML export, and thumbnails).

## Installed Project Skills
Read the relevant skills before acting.

- **Required for every video edit and revision.** Read and apply [editing-storytelling](.agents/skills/editing-storytelling/SKILL.md) for editorial decisions and review, including small fixes.
- `.agents/skills/screencast-editor/SKILL.md` — End-to-end editing workflow, visual-motion silence guard, EDL schema, and QC gate.
- `.agents/skills/hyperframes-graphics/SKILL.md` — HyperFrames HTML/GSAP intros, explainers, and transparent alpha overlays.
- `.agents/skills/elevenlabs-audio/SKILL.md` — ElevenLabs Scribe ASR, Audio Isolation, SFX generation, and −14 LUFS mastering.
- `.agents/skills/thumbnail-studio/SKILL.md` — Sharp frame extraction, contact sheets, HTML compositing, and mobile safe-zone QA.
- `.agents/skills/yt-chapters/SKILL.md` — YouTube chapters in Build With Hussain's zero-padded `HH:MM:SS Title` format derived from final timeline maps and output transcripts.
- `.agents/skills/snatch-cam/SKILL.md` — Reading and editing Snatch Cam takes (`take.json`, `segments.json`, `activity.jsonl`, `pointer.csv`, and `get_activity` / `snatch activity`).
- Plus global HyperFrames skills (`hyperframes`, `hyperframes-cli`, `hyperframes-registry`, `media-use`).

## Hard Engineering Guardrails
1. **Visual-Activity Silence Guard:** Never cut a `[SILENT_ACTION]` window without inspecting `work/silent_actions/action_*.png`. Keep productive typing/UI demos at `1.0x` or speed-ramp (`1.5x–2.0x`); cut confirmed thinking/hunting motion, URL typing, or load flashes and record each reason in `edl.allow_drop_silent_actions`.
2. **Deterministic Frame Math:** Always edit via `work/edl.json` and run `scripts/assemble.py`. Never compute raw FFmpeg filtergraphs by hand when `assemble.py` handles same-frame A/V cuts, 30ms audio fades, VP9 alpha decoding, and word-mapped captions.
3. **Measured QC Before Delivery:** Always run `scripts/verify_edit.py`, check `work/qc/qc_report.json`, and visually inspect `work/qc/boundary_*.png` and `output/thumbnail_qa.png`.
4. **Always Deliver NLE Escape Hatches:** Run `scripts/export_xml.py` so the user gets `output/timeline.fcpxml` (DaVinci Resolve / FCP) and `output/timeline_premiere.xml` (Premiere Pro) alongside `output/final.mp4`.
