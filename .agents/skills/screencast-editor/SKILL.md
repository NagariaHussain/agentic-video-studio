---
name: screencast-editor
description: End-to-end AI agent workflow for editing real screencast + talking-head videos (switching between talking head, PiP, and screen-only, with visual-motion silence protection, HyperFrames explainers, ElevenLabs audio, FCPXML export, measured QC, and archiving approved projects and Shorts).
---

# Screencast + Talking-Head Editor Skill

Use this workflow for first cuts and revisions. **Always read and apply [editing-storytelling](../editing-storytelling/SKILL.md) before editing**, including when fixing a single review comment.

## Starting from review feedback

- Identify the reviewed file by its full path and version. In BWH Review, match the video ID before pulling comments. Read ranges and attachments as well as point comments. Preserve the reviewed render and its matching EDL and timeline map.
- Locate each note using that version’s timeline map, cut ID, and source time. Inspect the surrounding footage and transcript, including discarded takes when context is missing. Track the fix by source or cut ID as earlier edits shift output timestamps.
- Reuse unchanged source analysis. Apply the relevant steps below to the revision and check the new render at its updated timestamps.

## Golden Rules (Non-Negotiable)
1. **Never count frames in your head.** Write `work/edl.json` using timestamps from `work/takes_packed.md` and `work/words.json`; let `scripts/assemble.py` do all frame math.
2. **Visual-Activity Silence Guard (Anti-Skipped-Screen Rule):**
   - `scripts/ingest.py` tests every silence window (`> 0.6s`) for pixel motion on the screen track and tags it as either `[DEAD_AIR]` or `[SILENT_ACTION]`.
   - **NEVER blindly cut a `[SILENT_ACTION]` interval.** Always inspect its 3-panel preview strip (`work/silent_actions/action_*.png`) first.
   - If the creator is typing, scrolling, clicking, or showing a UI update silently:
     - Keep it at `speed: 1.0` if short (< 3s) or crucial, OR
     - Keep it with a smooth speed-ramp (`speed: 1.5` to `2.0`) if it's a longer silent typing stretch.
   - After inspection, omit only confirmed retakes, mistakes, irrelevant activity, or loading intervals that contain no necessary demo step. For mixed intervals preserve the click, meaningful action, and result. Record each intentional exclusion in `edl.allow_drop_silent_actions` and its reason in the edit notes.
   - Carry reviewed exclusions and reasons into revisions only when the source, interval, and decision still match. Recheck changed intervals. Never copy a warning list into the allowlist to make QC pass.
3. **Never trust "looks fine" — verify measurably.** Always run `scripts/verify_edit.py` and read `work/qc/qc_report.json` plus inspect the boundary filmstrip PNGs in `work/qc/`. Cap self-correction loops at 3 passes.

## Step-by-Step Pipeline

### Step 1: Ingest & Visual Silence Scan
```bash
uv run python scripts/ingest.py
```
- Supports **dual-track** (`input/cam*.mp4` + `input/screen*.mp4`) or **single-file** (`input/draft.mp4`).
- Outputs `work/manifest.json`, `work/audio_raw.wav`, and `work/silent_actions/*.png`.

### Step 2: Word-Level Transcription (ElevenLabs Scribe, Cached)
```bash
uv run python scripts/transcribe.py
```
- Uses ElevenLabs Scribe (`ELEVENLABS_API_KEY`) and caches by audio SHA-256.
- Produces `work/words.json` and `work/takes_packed.md` (with `[SILENT_ACTION]` and `[DEAD_AIR]` tags interleaved chronologically).

### Step 3: Editorial Plan & `work/edl.json`
1. Read `work/takes_packed.md` and visually inspect every `work/silent_actions/*.png` strip.
2. Identify:
   - Bad takes / false starts / `[DEAD_AIR]` pauses to cut.
   - **Layout switches per cut** (in dual-track mode):
     - `"talking_head"` — hooks, stories, key insights, conclusions. Use straight cuts at the same scale by default. Reserve a zoom cut for a visibly abrupt jump, then hold that framing through nearby trims. Never alternate zoom by cut number.
     - `"pip"` — live demos & walkthroughs using the **4:5 Frosted Glass Mat portrait card** (`280×350` inner portrait crop, `10px` live-blurred frosted mat, layered drop shadow, `bottom-left` corner by default for lead-room eyeline into the screen UI and clear of right-side controls). Keep the face crop fixed at `"zoom": 1.0` in every corner. Animate the whole card on entry and exit. Check the renderer’s placement controls before using per-cut overrides. The stock assembler reads `brand.json`’s `pip.corner`, while `pip_right` is specific to the Astra renderer.
     - `"screen_only"` — dense terminal/code or full-width UI demos where even a corner portrait card would cover active widgets/variant pills.
     - `"split"` — side-by-side 68% screen / 32% camera.
   - **Graphics.** Follow the [HyperFrames graphics skill](../hyperframes-graphics/SKILL.md) for the Framework title, diagram, interlude, and URL treatments. Use `edl.intro` or `edl.inserts` for standalone cards. Use `edl.overlays` for a panel that wipes over ongoing footage while the narration continues.
   - **Transparent lower-third / callout overlays** (`edl.overlays`) anchored to exact spoken words (`anchor_word` + `reveal_sec: 0.35`).
   - **ElevenLabs SFX** cues (`sfx: {"prompt": "...", "duration_seconds": 1.0}`).
3. Present a concise plain-English cut plan to the user for quick approval (unless asked to run straight through), then write `work/edl.json`.
4. **Check both edges of every dialogue cut.** Compare frame-aligned source boundaries with the intended first and last words and their neighbors in `work/words.json`. Check independently for a boundary inside a word and for padding that includes an entire unwanted word from the adjacent take. Audition uncertain boundaries. Keep the source transcript intact.

### Step 4: Audio Cleanup, HyperFrames Graphics, Assembly, XML & QC
```bash
uv run python scripts/audio_enhance.py
uv run python scripts/render_graphics.py --quality looks
uv run python scripts/assemble.py
uv run python scripts/export_xml.py
uv run python scripts/verify_edit.py
uv run python scripts/thumbnails.py
```

### Step 5: Inspect & Deliver
- **Review the rendered file.** Listen to changed joins at normal speed, including the preceding and following sentences. Watch the frames around clicks, loads, app switches, and PiP moves for flashes, unexpected windows, or covered controls. Check long screen-only stretches for a missed camera return. The automated verifier does not check dialogue completeness or framing.
- **Revisit each requested fix** in the new render and check the neighboring cuts for regressions. Track the original note, new time, and outcome. Report any unresolved items.
- Check the EDL for PiP zooms and full-screen zoom reversals within about ten seconds. Watch flagged joins at normal speed, remove rapid back-and-forth changes, and verify that the face stays the same size inside the PiP card.
- Read `work/qc/qc_report.json` and verify `duration_match`, `loudness_target`, and `silent_action_guard`. Compare flagged intervals with the prior version and report outstanding warnings even if the count is unchanged.
- Visually inspect boundary filmstrips (`work/qc/boundary_*.png`) and `output/thumbnail_qa.png`.
- **Keep versions together.** Save the render, EDL, timeline map, QC report, and exports for each revision. For BWH Review, pair `output/<project>/final_vN.mp4` with `work/<project>/edl_vN.json` and `work/<project>/timeline_map_vN.json`. Set the map’s `output_video` to the exact render path. The stock verifier reads `work/timeline_map.json` even with `--video` and `--edl`, so confirm it is using the matching map.
- Deliver links to the actual MP4, Resolve/FCP and Premiere timelines, and thumbnail for the requested edit. When opening BWH Review, confirm the returned path and duration match the intended version.

### Step 6: Archive the approved project

- **Always finish an approved project with a verified archive.** Keep working drafts in the studio during review. Once the deliverables are settled, prepare [the project selection file](references/archiving.md) at `work/archives/<slug>.json`. Match the exact approved long edit and each approved Short to its own EDL, map, QC, timelines, cover and captions. Check version names against review history. Include only this project's footage, assets, transcripts and drafts.
- Run `uv run python scripts/archive_project.py <slug> --dry-run`, check the listed versions, warnings and space, then run it again without `--dry-run`. The permanent home is `~/Movies/Video Projects/YYYY-MM-<slug>/`. Keep clean publishing filenames in `01-final` and numbered `02-shorts` folders. Preserve originals, assets, editable media and feedback separately.
- Confirm the archived videos probe correctly and every XML media URL resolves inside the archive. Link `project.md` and report missing items, draft copy and outstanding QC warnings. Keep original review paths and files intact. Archiving grants no permission to delete, overwrite or publish anything.
