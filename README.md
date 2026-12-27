# Agentic Video Studio — Research, Benchmarks & Screencast Editing POC

Deep research, live evaluations, Frappe UI Espresso 2.0 design tokens, Scarlet/Cinetic configs, and a working **HyperFrames + ElevenLabs + FFmpeg + FCPXML + Thumbnail** editing pipeline tailored for **screencasts & talking-head tutorials** (switching between talking head, screen + PiP, and screen-only, with intros, explainers, and silent-screen protection).

---

## What's Inside This Repo

### 1. Research & Benchmarks
- **[docs/ai-agent-video-editing-report-2026.md](docs/ai-agent-video-editing-report-2026.md)** — Full late-2026 research report synthesized across Gemini 4 Neon, Claude Opus 5.5, and GPT-6.1 Terra (NLE MCPs incl. Resolve 21.1 native MCP & Premiere/FCP/Descript, open-source skills/repos, programmatic graphics, audio chains, hybrid thumbnails, and talking-head / tutorial / short-film playbooks).
- **[docs/ecosystem-comparison.md](docs/ecosystem-comparison.md)** — Deep dive & live head-to-head benchmark comparing **Scarlet (`Forward-Future/scarlet`)**, **Cinetic v3 (`Leonxlnx/cinetic`)**, and **this POC**.
- **[evals/EVALUATION_REPORT.md](evals/EVALUATION_REPORT.md)** & **[scripts/eval_compare.py](scripts/eval_compare.py)** — Reusable objective evaluation harness scoring any two video edits on silent-action preservation, dead air, −14 LUFS loudness, visual cadence, and side-by-side contact sheets.

### 2. Frappe UI Espresso 2.0 Brand Kit (100% Offline)
- Pulled directly from `frappe/frappe-ui` (`00c1e153`):
  - **[brand.json](brand.json)** — Light + dark Frappe UI tokens (`"theme": "light"` or `"dark"`), PiP geometry, audio targets (`-14 LUFS`), and caption settings.
  - **[graphics/vendor/frappe-tokens.css](graphics/vendor/frappe-tokens.css)** & **[graphics/vendor/fonts/](graphics/vendor/fonts/)** (`Inter.var.woff2`, `Inter-Italic.var.woff2`).
  - **[graphics/](graphics/)** — HyperFrames v0.10 HTML/GSAP templates (`intro`, `explainer`, transparent alpha `lower-third`, and `thumbnail`).

| Intro Card | Explainer Card | Transparent Alpha Lower-Third | Thumbnail + Mobile Safe-Zone QA |
| :---: | :---: | :---: | :---: |
| ![Intro](docs/previews/frappe_intro.png) | ![Explainer](docs/previews/frappe_explainer.png) | ![Lower Third](docs/previews/frappe_lower_third.png) | ![Thumbnail QA](docs/previews/thumbnail_qa.png) |

### 3. Scarlet Desktop Kit (Ready to Import on Mac)
- **[scarlet/frappe-ui.style.json](scarlet/frappe-ui.style.json)** — Verified (`HTTP 201 imported=True` on Scarlet v0.1.1397) portable style guide with Frappe UI Espresso 2.0 rules, caption styling, and embedded HTML graphics.
- **[scarlet/frappe-tutorial/SKILL.md](scarlet/frappe-tutorial/SKILL.md)** — Custom `/frappe-tutorial` Scarlet skill preserving silent on-screen coding/demos via `/speed-through-waits`.

### 4. Working Screencast Editing POC & Agent Skills
- **Visual-Activity Silence Guard (`scripts/ingest.py` + `scripts/verify_edit.py`):** Measures pixel motion on the screen track during every silence window (`> 0.6s`) to distinguish `DEAD_AIR` (safe to cut) from `SILENT_ACTION` (protected — generates a 3-panel contact strip in `work/silent_actions/`, tags it inline in `work/takes_packed.md`, supports `1.5×–2.0×` speed-ramps, and fails QC if accidentally dropped!).
- **Agent Skills (`.agents/skills/`, symlinked to `.claude/skills/`):**
  - `screencast-editor`, `hyperframes-graphics`, `elevenlabs-audio`, `thumbnail-studio`.
- **Deterministic Pipeline (`scripts/`):** `ingest.py` → `transcribe.py` (ElevenLabs Scribe cached) → `audio_enhance.py` (ElevenLabs Audio Isolation + SFX + two-pass −14 LUFS) → `render_graphics.py` (HyperFrames) → `assemble.py` (FFmpeg multi-layout + alpha + captions) → `export_xml.py` (FCPXML 1.13 + Premiere xmeml) → `verify_edit.py` (boundary filmstrips + waveforms + `ebur128`) → `thumbnails.py` (sharpness ranking + 1280×720 + 200px safe-zone QA).

![Visual Silence Guard Example](docs/previews/silent_action_strip.png)

### 5. Nitpick, the Video Review App
<img src="review-app/assets/nitpick.svg" width="64" alt="Nitpick logo">

Nitpick is a native macOS app to review a cut, add notes on the timeline, and give them to an agent. See the **[Nitpick README](review-app/README.md)**.

---

## macOS (Apple Silicon) Quickstart

### 1. Clone & Install Dependencies
```bash
git clone https://github.com/NagariaHussain/agentic-video-studio.git
cd agentic-video-studio

# Prerequisites (if not already installed)
brew install ffmpeg node uv

# Install HyperFrames + Python deps + headless Chrome
npm install
uv sync
npm run browser:ensure

# Optional: install official HyperFrames skills globally for Claude Code / Codex / Antigravity
npm run skills:update
```

### 2. Configure API Keys
```bash
cp .env.example .env
# Add ELEVENLABS_API_KEY (for Scribe word-level transcription, Audio Isolation, and SFX)
```
*(Without an API key, the pipeline still runs offline using local FFmpeg cleanup, procedural SFX, and imported/fallback transcripts.)*

### 3. Edit Your Real Draft Video (This POC)
Drop your raw footage into `input/`:
- **Dual-track (recommended):** `input/cam.mp4` (talking head + mic) and `input/screen.mp4` (screen recording)
- **Single-file:** `input/draft.mp4`

Then run (or ask Claude Code / Codex / Antigravity using `.agents/skills/screencast-editor/SKILL.md`):
```bash
uv run python scripts/ingest.py
uv run python scripts/transcribe.py
# -> Review work/takes_packed.md & work/silent_actions/*.png, then author work/edl.json
uv run python scripts/run_all.py --quality looks
```

Outputs land in `output/`: `final.mp4`, `timeline.fcpxml` (Resolve / FCP), `timeline_premiere.xml` (Premiere), `thumbnail.png`, and `thumbnail_qa.png`.

### 4. Test Scarlet on Mac & Compare Head-to-Head
1. Download the latest macOS Apple Silicon `.dmg` from [Forward-Future/scarlet releases](https://github.com/Forward-Future/scarlet/releases/latest).
2. In Scarlet: **Settings → Styles → Import** `scarlet/frappe-ui.style.json` (set as Default), and add `scarlet/frappe-tutorial/SKILL.md` under **Settings → Skills**.
3. Edit the same draft in Scarlet, export an MP4, and run our objective comparison:
   ```bash
   uv run python scripts/eval_compare.py \
     --a output/final.mp4 \
     --b ~/Downloads/scarlet_export.mp4
   ```

### 5. Optional: Add Cinetic v3 for Hero Intros & Launch Clips
```bash
# Codex CLI
codex plugin marketplace add Leonxlnx/cinetic
codex plugin add cinetic@cinetic

# Or inside Claude Code
/plugin marketplace add Leonxlnx/cinetic
/plugin install cinetic@cinetic
```
