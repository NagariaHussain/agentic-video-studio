---
name: screencast-editor
description: End-to-end AI agent workflow for editing real screencast + talking-head videos (switching between talking head, PiP, and screen-only, with visual-motion silence protection, HyperFrames explainers, ElevenLabs audio, FCPXML export, and measured QC).
---

# Screencast + Talking-Head Editor Skill

Use this skill whenever the user drops raw draft footage into `input/` and asks to edit a screencast or talking-head tutorial.

## Golden Rules (Non-Negotiable)
1. **Never count frames in your head.** Write `work/edl.json` using timestamps from `work/takes_packed.md` and `work/words.json`; let `scripts/assemble.py` do all frame math.
2. **Visual-Activity Silence Guard (Anti-Skipped-Screen Rule):**
   - `scripts/ingest.py` tests every silence window (`> 0.6s`) for pixel motion on the screen track and tags it as either `[DEAD_AIR]` or `[SILENT_ACTION]`.
   - **NEVER blindly cut a `[SILENT_ACTION]` interval.** Always inspect its 3-panel preview strip (`work/silent_actions/action_*.png`) first.
   - If the creator is typing, scrolling, clicking, or showing a UI update silently:
     - Keep it at `speed: 1.0` if short (< 3s) or crucial, OR
     - Keep it with a smooth speed-ramp (`speed: 1.5` to `2.0`) if it's a longer silent typing stretch.
   - Only omit a `SILENT_ACTION` window if you inspected the strip and confirmed it's a mistake/retake — and add its ID to `edl.allow_drop_silent_actions`.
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
     - `"pip"` — live demos & walkthroughs using the **4:5 Frosted Glass Mat portrait card** (`280×350` inner portrait crop, `10px` live-blurred frosted mat, layered drop shadow, `bottom-left` corner by default for lead-room eyeline into the screen UI and clear of right-side controls). Keep the face crop fixed at `"zoom": 1.0` on both sides, including `"pip_right"`. Animate the whole card on entry and exit.
     - `"screen_only"` — dense terminal/code or full-width UI demos where even a corner portrait card would cover active widgets/variant pills.
     - `"split"` — side-by-side 68% screen / 32% camera.
   - **Graphics.** Follow the [HyperFrames graphics skill](../hyperframes-graphics/SKILL.md) for the Framework title, diagram, interlude, and URL treatments. Use `edl.intro` or `edl.inserts` for standalone cards. Use `edl.overlays` for a panel that wipes over ongoing footage while the narration continues.
   - **Transparent lower-third / callout overlays** (`edl.overlays`) anchored to exact spoken words (`anchor_word` + `reveal_sec: 0.35`).
   - **ElevenLabs SFX** cues (`sfx: {"prompt": "...", "duration_seconds": 1.0}`).
3. Present a concise plain-English cut plan to the user for quick approval (unless asked to run straight through), then write `work/edl.json`.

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
- Check the EDL for PiP zooms and full-screen zoom reversals within about ten seconds. Watch flagged joins at normal speed, remove rapid back-and-forth changes, and verify that the face stays the same size inside the PiP card.
- Read `work/qc/qc_report.json` — verify `duration_match`, `loudness_target`, and `silent_action_guard` all pass.
- Visually inspect boundary filmstrips (`work/qc/boundary_*.png`) and `output/thumbnail_qa.png`.
- Deliver links to `output/final.mp4`, `output/timeline.fcpxml` (Resolve/FCP), `output/timeline_premiere.xml` (Premiere), and `output/thumbnail.png`.
