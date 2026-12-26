# Agentic Screencast Studio — Agent Instructions

## IMPORTANT — Required for every video edit

**Always read and apply [editing-storytelling](.agents/skills/editing-storytelling/SKILL.md) (P0 → P4) before planning, cutting, revising, or reviewing a video.** This includes small fixes from timestamped feedback. Preserve the reason for each demo, deduplicate repeated rituals, keep thoughts complete, and check the finished sequence in context.

Use [screencast-editor](.agents/skills/screencast-editor/SKILL.md) alongside it for the edit decision list (EDL), silent-action classification, rendering guardrails, and final checks. For revisions, start from the version the user reviewed and verify each change in the new render. See `CLAUDE.md` for pipeline guardrails.

## Pipeline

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
10. **After project approval, archive the final edit and approved Shorts** with `uv run python scripts/archive_project.py <slug>`. Follow [screencast-editor, Step 6](.agents/skills/screencast-editor/SKILL.md) to select versions and verify the permanent library copy before any workspace cleanup.

## Composition & Framing Defaults
- **Cognitive-Mode Layout:** Keep talking-head `pip` on for active screen demos (using `screen_only` sparingly for dense full-canvas UI, and smooth eased screen zoom when the active UI is a small region like a phone mirror). Whenever the screen is static/waiting and the presenter steps back to explain a concept, compare options, or share an opinion, cut out to full `talking_head`, then return to `pip` when live UI resumes.
- **PiP Eyeline & Placement:** Check which direction the speaker looks toward their screen and place PiP so their gaze leads **inward toward the UI** (`bottom-left` when looking right). Recheck active UI after each app/view switch: if `bottom-left` covers a sidebar or control, move to `bottom-right` and mirror only the camera (`hflip`) to preserve inward gaze (or use a clear upper corner if both lower corners are busy), returning to default once clear. Keep PiP face crop fixed at `zoom: 1.0`.
- **Animated PiP Entrances & Exits:** Smoothly animate the PiP card entering/exiting (`~220–280ms` eased slide/fade, never harsh pops), using `:format=rgb` for internal RGBA compositing before alpha fades.
- **Verbal Filler & Dictation Hygiene (Hussain):** Trim `"uh"`, `"um"`, excess `"right?"` / `"right"`, repeated-word fumbles, and sluggish mid-sentence pauses wherever the audio splice is clean without clipping adjacent words; `1.5×–2.0×` speed-ramp silent dictation paste/submit beats and ramp-mute stray non-speech noise spikes in silent typing windows.
- **Default Outro Transition:** End every video with a slow **fade-to-black** (video + audio tail, `1.2–1.5s`) as the standard outro.
