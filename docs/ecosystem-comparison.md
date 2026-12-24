# Ecosystem Deep Dive & Head-to-Head Evaluation (Dec 2026)

Companion to [ai-agent-video-editing-report-2026.md](./ai-agent-video-editing-report-2026.md), evaluating the three leading open-source agentic video approaches for **screencast + talking-head tutorials** and **product launch graphics**.

---

## 1. The 3-Tool Division of Labor

| Tool | Best Role | Strengths | Limitations |
| :--- | :--- | :--- | :--- |
| **[Scarlet](https://github.com/Forward-Future/scarlet)** (`v0.1.1397`, MIT) | **Interactive rough cuts, talking-head ↔ screen framing, & cut review** | Native Tauri desktop NLE (`\` Before/After toggle, Keep/Revise/Reject), `/tutorial` + `/speed-through-waits`, `screen_motion` bounding boxes + `screen_area` window tracking, `keepClear` mic/face collision checks, blazing-fast 3s exports, BYO Claude/Codex/Gemini plans, `export_otio`, MCP server (`scarlet-engine mcp`). | Very young (launched Nov 2026, rapid churn); heavy token burn on 40+ min passes; local DSP rather than ElevenLabs Audio Isolation; no dedicated thumbnail studio; Ubuntu headless Chrome requires AppArmor profile from `.deb`. |
| **[Cinetic v3](https://github.com/Leonxlnx/cinetic)** (`v3.0.0`, MIT, ~11.8k stars) | **High-craft 15–60s intros, launch films, kinetic type, & pacing review** | Real motion-design & directing craft (`cinetic-studio` Python/Skia/HarfBuzz/OpenCV + `cinetic` Remotion kit); measured glyph baselines; `tempo.py` 10 Hz visual pacing audit; `review.py` / `pair.html` / `listen.html` local review decks; renderer-agnostic directing guides. | Not a live-action/talking-head editor (no ASR, no retake removal, no PiP switching, no dialogue isolation, no FCPXML/OTIO, no thumbnails). |
| **This POC** (`agentic-screencast-studio`) | **Lean CLI pipeline, ElevenLabs audio, Frappe UI Espresso 2.0 graphics, QC gates, & thumbnails** | Visual-Activity Silence Guard (`SILENT_ACTION` vs `DEAD_AIR` + 3-panel inspection strips + hard QC gate), ElevenLabs Scribe + Audio Isolation + SFX, vendored offline **Frappe UI Espresso 2.0** (`InterVar`) HyperFrames templates, guaranteed −14 LUFS mastering, FCPXML 1.13 + Premiere xmeml export, 1280×720 thumbnails + 200px smartphone safe-zone QA. | Headless CLI (no interactive scrub/timeline GUI like Scarlet); static layout presets (`talking_head`, `pip`, `screen_only`, `split`) instead of dynamic window-tracking zooms. |

---

## 2. Live Benchmark: This POC vs. Scarlet v0.1.1397 (Headless)

Both engines were run on the exact same synthetic dual-track 16s 1080p footage (`cam_demo.mp4` + `screen_demo.mp4`) with the identical word-level transcript, testing:
- Removal of static `DEAD_AIR` (`3.40–5.60s`),
- Preservation & `1.75×` speed-ramping of a silent terminal demo (`SILENT_ACTION`, `8.90–12.60s`),
- Talking-head ↔ PiP ↔ screen-only layout transitions,
- Frappe UI Espresso 2.0 style portability (`scarlet/frappe-ui.style.json` imported with `HTTP 201, imported=True`).

| Metric | This POC (HyperFrames + ElevenLabs + Frappe UI) | Scarlet v0.1.1397 (Headless Engine + Frappe Style) |
| :--- | :--- | :--- |
| **Objective Craft Score (0–100)** | **100.0** | **80.0** *(deducted for un-leveled raw audio & skipped Chrome graphics in non-root Linux)* |
| **MP4 Export Speed** | ~13s assembly (+ ~40s HyperFrames draft renders) | **3.25s** |
| **Silent-Action Preservation** | **1/1** (`0.0s` static dead air) | **1/1** (`0.0s` static dead air) |
| **Integrated Loudness (target −14 LUFS)** | **`-13.9 LUFS`** (`TP -5.1 dBFS`) | `-7.8 LUFS` raw (`TP -1.6 dBFS`; requires `/even-levels` pass) |
| **NLE Interchange** | `FCPXML 1.13` + `FCP7 xmeml` | Native `export_otio` (OpenTimelineIO) |
| **Thumbnail + 200px Mobile QA** | Built-in (`output/thumbnail.png` + `thumbnail_qa.png`) | Not built-in |

![Side by Side Evaluation](./previews/side_by_side.png)

### Key Operational Takeaways Discovered Live
1. **`screen_motion` vs. `SILENT_ACTION`:** Scarlet's 4×/sec `screen_motion` outputs exact bounding boxes (`[6.3%, 50%, 87.5%, 58.3%]`), ideal for automatic pane zooms; our `ingest.py` flags the full contiguous silent interval (`8.90–12.60s`, `motion=0.124`) with a 3-panel contact strip and a hard QC check in `verify_edit.py`.
2. **Scarlet AppArmor & Low-Disk Gotchas (Linux):** On Ubuntu 24.04, Scarlet's Chrome `graphic_render` needs the AppArmor profile installed by its `.deb` (works out of the box on macOS `.dmg` or root-installed `.deb`). Scarlet's render scheduler also silently pauses in `waiting=1` if `--data` sits on a partition with <4 GB free.
3. **Scarlet First-Run Cold Start:** First media import auto-triggers a ~1.5 GB local `whispercpp` model download and blocks MCP timeline tools until a transcript exists (one-time on desktop).
4. **PiP Semantics in Scarlet:** Use Scarlet's higher-level `pictureLayout` / `timeline_framing` tools rather than raw clip `x/y/scale` coordinates.

---

## 3. Recommended Mac Testing Plan

1. **Test your first real draft in Scarlet Desktop** using `scarlet/frappe-ui.style.json` + `scarlet/frappe-tutorial/SKILL.md` for interactive rough cuts, Before/After review, and window-aware screen zooms.
2. **Run the same raw footage through this POC** (`uv run python scripts/ingest.py`, `transcribe.py`, `run_all.py`) with your `ELEVENLABS_API_KEY` for ElevenLabs Scribe + Audio Isolation + Frappe UI HyperFrames graphics + thumbnails.
3. **Score both exports head-to-head** with:
   ```bash
   uv run python scripts/eval_compare.py \
     --a output/final.mp4 \
     --b ~/path/to/scarlet_export.mp4
   ```
4. **Use Cinetic v3 (`cinetic-studio`)** whenever you want a higher-craft 15–30s animated intro or product launch sequence (and borrow its `tempo.py` for visual pacing audits).
