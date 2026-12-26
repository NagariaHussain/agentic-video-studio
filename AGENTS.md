# Agentic Screencast Studio — Agent Instructions

## IMPORTANT — Required for every video edit

**Always read and apply [editing-storytelling](.agents/skills/editing-storytelling/SKILL.md) before planning, cutting, revising, or reviewing a video.** This includes small fixes from timestamped feedback. Preserve the reason for each demo, keep thoughts complete, and check the finished sequence in context.

Use [screencast-editor](.agents/skills/screencast-editor/SKILL.md) alongside it for the edit decision list (EDL), silent-action review, rendering, and final checks. For revisions, start from the version the user reviewed and verify each change in the new render. See `CLAUDE.md` for pipeline guardrails.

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

## Composition & Framing Notes
- **PiP Eyeline / Lead Room:** Always check which direction the speaker looks toward their screen in the camera track and place the PiP card on the side so their gaze leads **inward toward the UI**, never off the outer edge of the frame (e.g., if the speaker looks right toward their monitor, place the PiP on the **bottom-left**).
- **PiP by Default (`screen_only` is the minority):** Keep talking-head PiP on for the majority of screen demos so viewers stay connected to the presenter; drop to `screen_only` only when dense/critical UI needs the entire canvas (e.g. mobile view inspection, tight modals), then bring PiP back.
- **PiP placement.** Recheck the active UI after each app or view switch. If the bottom-left card covers it, move the card to the bottom-right and mirror the camera to preserve inward gaze. Try a clear upper corner if both lower corners are busy. Return to the default once the action clears.
- **Animated PiP Entrances & Exits:** Smoothly animate the PiP card entering/exiting (eased slide/scale/fade via `ease-out` / `ease-in-out`, never harsh sudden pops).
- **Verbal Filler Hygiene (Hussain):** Trim excess `"right?"` / `"right"` verbal fillers wherever the audio splice is clean without clipping adjacent words.
- **Default Outro Transition:** End every video with a slow **fade-to-black** (video + audio tail, ~1.2–1.5s) as the standard outro.
