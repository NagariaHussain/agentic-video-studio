---
name: screencast-editor
description: End-to-end AI agent workflow for editing real screencast + talking-head videos (switching between talking head, PiP, and screen-only, with visual-motion silence protection, HyperFrames explainers, ElevenLabs audio, FCPXML export, measured QC, and archiving approved projects and Shorts).
---

# Screencast + Talking-Head Editor Skill

Use this workflow for first cuts and revisions. **Always read and apply [editing-storytelling](../editing-storytelling/SKILL.md) (P0 → P4) before editing**, including when fixing a single review comment.

## Starting from review feedback

- Identify the reviewed file by its full path and version. In BWH Review, match the video ID before pulling comments. Read ranges, annotations, and attachments as well as point comments. Preserve the reviewed render and its matching EDL and timeline map.
- Locate each note using that version's timeline map, cut ID, and source time. Inspect the surrounding footage and transcript, including discarded takes when context is missing. Track each fix by source time or cut ID as earlier edits shift output timestamps.
- Reuse unchanged source analysis and content-hashed segment caches when iterating so revisions render fast. Verify every fix in the new render at its updated timestamps.

## Golden Rules (Non-Negotiable)

1. **Never count frames in your head.** Write `work/edl.json` using timestamps from `work/takes_packed.md` and `work/words.json`; let the assembler handle all frame-aligned math.
2. **Visual-Activity Silence Guard (Inspect Before Classifying):**
   - `scripts/ingest.py` tests every silence window (`> 0.6s`) for screen pixel motion and tags it as `[DEAD_AIR]` or `[SILENT_ACTION]`.
   - **NEVER blindly cut a `[SILENT_ACTION]` interval.** Always inspect its 3-panel preview strip (`work/silent_actions/action_*.png`) first, then classify it into one of three outcomes:
     1. **Productive UI progress** (real typing, scrolling results, meaningful clicks, voice-dictation paste + submit) → keep at `speed: 1.0` if short (`< 3s`) or crucial, or speed-ramp (`speed: 1.5` to `2.0`).
     2. **Thinking / hunting / idle motion** (mouse wandering, clicking around hunting for a button, eye-shuffling waits, browsing while deciding what to prompt next) → **cut**.
     3. **Ritual navigation & loading flashes** (typing a URL linked below, address-bar autocomplete, blank/white page-load flashes, confirmed retakes, private windows) → **cut** and land cleanly on the first fully-painted frame of the result.
   - Record every intentional exclusion in `edl.allow_drop_silent_actions` with its specific reason in edit notes. Carry reviewed exclusions into revisions only when the source interval and decision still match; never rubber-stamp a warning list to make QC pass.
3. **Never trust "looks fine" — verify measurably and in motion.** Always run QC (`qc_report.json`), inspect boundary filmstrips + waveforms, and inspect **30fps transition tile strips** across PiP swaps and screen zooms. Cap self-correction loops at 3 passes.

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

### Step 3: 4-Pass Editorial Plan & `work/edl.json`
Read `work/takes_packed.md`, visually inspect all `work/silent_actions/*.png` strips, and build `work/edl.json` in priority order matching [editing-storytelling](../editing-storytelling/SKILL.md):

1. **Pass 1 — Macro Story, Deduplication & Visual Truth (P0):**
   - Drop bad takes, false starts, dead waits, **duplicate setup rituals** across the full video, and **ritual URL typing / load flashes** (land on the first painted frame; use a short frame hold if speech starts `<0.7s` early).
   - Check that every spoken claim matches what is actually on screen and every join reads smoothly with no orphaned bridges.
2. **Pass 2 — Cognitive-Mode Layout & Framing (P2):**
   - `"pip"` — default for live demos (`280×350` inner 4:5 portrait crop, `10px` live-blurred frosted mat, drop shadow, `bottom-left` for inward eyeline). Keep face crop at `"zoom": 1.0` in every corner and animate card enter/exit smoothly.
   - `"pip_right"` — mirrored `bottom-right` (`hflip`) whenever left-side chrome/sidebars are active (check renderer support; stock `assemble.py` reads `brand.json` `pip.corner`, while custom project renderers support per-cut `pip_right`).
   - `"talking_head"` — intros, conclusions, AND **conceptual/opinion/comparison stretches while the screen is static or waiting**. Straight cuts (`zoom: 1.0`) by default; never alternate zoom automatically.
   - `"screen_only"` — sparingly for dense full-canvas UI; restore PiP promptly when clear.
   - `"split"` — side-by-side 68% screen / 32% camera when needed.
   - **Smooth screen zoom** — cubic ease-in/out onto small UI regions (e.g., phone mirroring window) while keeping PiP at `zoom: 1.0`.
3. **Pass 3 — Visual Proof, Graphics & Forward-Mined B-Roll (P3):**
   - Follow [hyperframes-graphics](../hyperframes-graphics/SKILL.md) for Framework title wipes, acronym expansions, clean UI proof zooms, site scrolls, narrated diagrams, URL cards, and interludes.
   - For conceptual workflow explanations on `talking_head`, mine `3–6s` of relevant full-screen B-roll from later in the screen recording over uninterrupted narration.
   - Add ElevenLabs SFX cues only where purposeful.
4. **Pass 4 — Micro-Dialogue Hygiene, Boundary Checks & Noise Sweep (P1):**
   - Sweep `"uh"`, `"um"`, excess `"right?"`, repeated-word fumbles, and sluggish `0.5–1.1s` stalls—especially during static-screen voice-dictated prompts (tighten speech, `1.5×–2.0×` speed-ramp the paste/submit beat).
   - **Enforce strict EDL invariants before rendering:**
     - Zero overlapping frames between adjacent chronological cuts (prevents multi-frame rewind glitches on layout/PiP swaps).
     - Zero mid-word clips and zero leaked neighbor words from adjacent takes at both edges of every cut.
   - Scan speech-free typing windows for stray non-speech audio spikes (`> -40 dB`) and ramp-mute (`20–30ms`) just those noise ranges.
5. Present a concise plain-English cut plan for approval (unless asked to run straight through), then write `work/edl.json`.

### Step 4: Audio Cleanup, Graphics, Assembly, XML & QC
```bash
uv run python scripts/audio_enhance.py
uv run python scripts/render_graphics.py --quality looks
uv run python scripts/assemble.py
uv run python scripts/export_xml.py
uv run python scripts/verify_edit.py
uv run python scripts/thumbnails.py
```

**FFmpeg Compositing Guardrails (for custom or project-specific assemblers):**
- Always use `:format=rgb` on internal RGBA PiP overlay steps before applying `fade=alpha=1` (prevents YUV chroma-box artifacts during PiP entrances/exits).
- Avoid unnecessary `-loop 1` streams on static PNG masks/mats; use single-frame PNG inputs (`eof_action=repeat`) and composite static PiP directly onto the screen stream to avoid `libavfilter` framesync deadlocks and speed up rendering.
- Put an explicit subprocess timeout on per-segment FFmpeg calls and cache rendered segments by content hash so revisions re-render only changed cuts.

### Step 5: Inspect & Deliver
- **Review the rendered file in motion and audio:**
  - Listen to changed joins at normal speed (including surrounding sentences) for clipped syllables, awkward breaths, or orphaned transitions.
  - Inspect **30fps transition tile strips** across PiP swaps/fades and smooth screen zooms (single still frames miss frame-rewind and alpha-fade glitches).
  - Watch around clicks, page loads, app switches, and PiP moves for load flashes, unexpected windows, or covered controls; check long `screen_only` stretches for missed camera returns.
- **Revisit every requested fix** at its new output timestamp and check neighboring cuts for regressions. Track original note, new timestamp, and outcome; report any unresolved items.
- **Read `qc_report.json`** and confirm `duration_match`, `loudness_target` (`-14.0 ± 2.5 LUFS`, true peak `<= -0.5 dBFS`), and `silent_action_guard` (`0` unexpected drops). Inspect `boundary_*.png` strips and `thumbnail_qa.png`.
- **Keep versions & BWH Review metadata cleanly paired:**
  - Preserve prior versions intact: pair `output/<project>/final_vN.mp4` with `work/<project>/edl_vN.json`, `work/<project>/timeline_map_vN.json`, `work/<project>/words_output.json`, QC report, and NLE XMLs (`timeline_vN.fcpxml` + `timeline_vN_premiere.xml`).
  - In `timeline_map_vN.json`, emit **only** `"output_video"` (exact resolved render path)—never also `"video"`, which causes a duplicate-field serde error in BWH Review and hides the color-coded timeline.
  - When opening in BWH Review, confirm the returned path and duration match the intended version. Deliver clickable links to the MP4, Resolve/FCP and Premiere XMLs, and thumbnail.

### Step 6: Archive the approved project

- **Always finish an approved project with a verified archive.** Keep working drafts in the studio during review. Once the deliverables are settled, prepare [the project selection file](references/archiving.md) at `work/archives/<slug>.json`. Match the exact approved long edit and each approved Short to its own EDL, map, QC, timelines, cover and captions. Check version names against review history. Include only this project's footage, assets, transcripts and drafts.
- Run `uv run python scripts/archive_project.py <slug> --dry-run`, check the listed versions, warnings and space, then run it again without `--dry-run`. The permanent home is `~/Movies/Video Projects/YYYY-MM-<slug>/`. Keep clean publishing filenames in `01-final` and numbered `02-shorts` folders. Preserve originals, assets, editable media and feedback separately.
- Confirm the archived videos probe correctly and every XML media URL resolves inside the archive. Link `project.md` and report missing items, draft copy and outstanding QC warnings. Keep original review paths and files intact. Archiving grants no permission to delete, overwrite or publish anything.
