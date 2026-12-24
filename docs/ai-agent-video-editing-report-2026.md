# Deep Research Report: AI Agents & Models for Editing Real Production Videos (Late 2026)

*Synthesized from parallel research streams across Gemini 4 Neon, Claude Opus 5.5, and GPT-6.1 Terra — current as of December 10, 2026.*

---

## Executive Summary

By late 2026, AI-assisted editing of **real live-action footage** (talking heads, tutorials, podcasts, documentaries, and short films) has crossed from novelty demos into daily production—**but not in the way most marketing demos suggest**.

The single most important architectural finding across working creators, studios, and open-source tools is:

> **The workflow that actually works in production does *not* have an AI agent click around or interactively edit a live NLE timeline.**
> Instead, the proven pattern is **decoupled**:
> 1. **Verbatim word-level transcription + local visual indexing** (never raw multi-gigabyte video fed directly to a text agent),
> 2. **Agentic editorial reasoning** writing a structured Edit Decision List (`edl.json` / cut manifest) or code-based graphic spec,
> 3. **Deterministic execution** (Python/TypeScript/FFmpeg doing all frame math—never asking an LLM to count frames),
> 4. **Editable NLE handoff** (`FCPXML`, `FCP7 XML / xmeml`, or `OpenTimelineIO`) + **alpha-channel motion graphic renders** (`ProRes 4444` / `WebM VP9`),
> 5. **Measured automated QC** (cut-boundary filmstrips, waveform checks, `ebur128` loudness, re-transcription diffs), followed by
> 6. **Human finishing** for narrative rhythm, performance selection, color, and emotional pacing.

### Top 5 Developments Defining Late 2026
1. **DaVinci Resolve Studio 21.1 shipped a native MCP server** (September 8, 2026, IBC), letting Claude, Claude Code, and Codex interface directly with Resolve Studio—though Resolve's underlying scripting API still cannot trim, razor, or move clips already on a timeline, making it best for *assistant-editor and finishing chores* rather than interactive timeline editing.
2. **Adobe has no official local MCP yet** for open Premiere Pro or After Effects projects (previewed at Adobe MAX on Nov 10, 2026; private beta slated for early 2027). Premiere's built-in **AI Assistant** is in public beta (Firefly credits; Adobe advises against client work), while **Media Intelligence** (on-device semantic search) and **Text-Based Editing** are mature daily staples.
3. **Coding agents + Agent Skills (`SKILL.md`) have created a real "video-as-code" & CLI editing stack**: `browser-use/video-use` (~31k stars), **Remotion's official 14 Agent Skills** (`remotion-dev/skills`), HeyGen's **HyperFrames**, `Bouliw/fcpxml-roughcut`, `DareDev256/fcp-mcp-server`, and **Descript's first-party hosted MCP** (`api.descript.com/v2/mcp`).
4. **Multimodal video models are great for search/logging/critique, terrible for frame-accurate cuts**: Gemini's native video input (including `media_processing="AGENTIC"`) and TwelveLabs excel at searching hours of footage and auditing retention, but on **VEBench (CVPR Findings 2026)** even Gemini 2.5 Pro achieved only **0.11 temporal IoU** for B-roll placement.
5. **Audio cleanup and hybrid thumbnail compositing deliver the highest immediate ROI**, while narrative pacing, performance choice, and subtext in documentaries and short films remain firmly human-led.

---

## 1. The Reference Architecture: How Agentic Video Editing Actually Works

```text
┌────────────────────────────────────────────────────────────────────────────┐
│  1. PERCEPTION & INDEXING LAYER (Local / Deterministic + Multimodal)       │
│  • Verbatim word-level ASR: ElevenLabs Scribe / CrisperWhisper / WhisperX  │
│  • Visual / Semantic Index: Jumper (local) / Premiere Media Intel /        │
│    TwelveLabs / Gemini native video (logging & selects only)               │
│  • ffprobe metadata + PySceneDetect shot boundaries                        │
└───────────────────────────────────┬────────────────────────────────────────┘
                                    ▼
┌────────────────────────────────────────────────────────────────────────────┐
│  2. AGENTIC EDITORIAL BRAIN (Claude Code / Codex / Gemini / Descript)      │
│  • Reads packed phrase transcript (~1/10 tokens of raw JSON) + key frames  │
│  • Governed by SKILL.md / CLAUDE.md / brand stylebook                      │
│  • Outputs: (a) plain-English plan [HUMAN GATE], (b) strict edl.json,      │
│    (c) motion graphic components (Remotion / Motion Canvas / HyperFrames)  │
└───────────────────────────────────┬────────────────────────────────────────┘
                                    ▼
┌────────────────────────────────────────────────────────────────────────────┐
│  3. DETERMINISTIC EXECUTION & INTERCHANGE (Zero LLM Frame Math)            │
│  • Rough cut -> FCPXML 1.13 / FCP7 XML (xmeml) / OTIO  OR  FFmpeg concat   │
│  • Graphics  -> ProRes 4444 (.mov) or WebM VP9 alpha overlays on Track V2  │
│  • Audio     -> Isolated stems -> Restoration -> Leveling/LUFS -> Mix      │
└───────────────────────────────────┬────────────────────────────────────────┘
                                    ▼
┌────────────────────────────────────────────────────────────────────────────┐
│  4. MEASURED VERIFICATION LOOP (Capped at ≤3 Self-Eval Passes)             │
│  • Boundary filmstrip + waveform PNGs at every cut (±1.5s)                 │
│  • ffprobe duration check + ebur128 loudness check (-14/-16 LUFS)          │
│  • Re-transcription diff against target script + XML DTD validation        │
│  • Separate "Critic Agent" audit -> [HUMAN APPROVAL GATE]                  │
└───────────────────────────────────┬────────────────────────────────────────┘
                                    ▼
┌────────────────────────────────────────────────────────────────────────────┐
│  5. HUMAN FINISHING IN NLE (Resolve / Premiere / FCP)                      │
│  • Fine rhythm, J/L cuts, reaction shots, color grading, final watch-thru  │
└────────────────────────────────────────────────────────────────────────────┘
```

### Why "The Model Never Watches the Video" (Literally)
Coding agents (Claude Code, Codex, Cursor) cannot natively stream multi-gigabyte 4K ProRes/MP4 files. Even multimodal video models like Gemini sample at ~1 fps by default (~100 tokens/sec at low res, ~300 at high res; up to ~3 hours at low res) and emit coarse ~1-second timestamps. Production systems therefore separate **semantic discovery** (multimodal vision / embeddings) from **frame-accurate cutting** (word-level ASR timestamps + audio waveform zero-crossings + deterministic frame math).

---

## 2. NLE Landscape & MCP Integrations (Late 2026 Reality Check)

| NLE / Platform | Native AI Capabilities (2025–2026) | Official MCP / Agent Status | Community Bridges & Hard Technical Limits |
| :--- | :--- | :--- | :--- |
| **DaVinci Resolve Studio (20 / 21.1)** | **AI IntelliScript** (script-to-timeline), **AI Multicam SmartSwitch** (audio + lip movement), **AI Audio Assistant**, **AI Animated Subtitles**, **Magic Mask v2**, **Voice Isolation**, **IntelliSearch**. *(All Studio-only.)* | **Native MCP shipped in Studio 21.1 (Sep 8, 2026)** via *File → Setup AI Assistants* (`ResolveMCP`). Thin bridge executing Python against Resolve's API; no documented destructive-op safeguards. | **[samuelgursky/davinci-resolve-mcp](https://github.com/samuelgursky/davinci-resolve-mcp)** (~4.7k stars, v5.x) is the mature community standard (37 compound tools, risk inspector, trap guards, offline `.drp/.drt` editing). **Hard API gap:** Resolve has **no API to trim, razor, split, slip, or move clips already on a timeline**. Workaround = build fresh timelines from source ranges (`AppendToTimeline`) or import FCPXML/OTIO. Multi-agent writes race on global "current timeline" state. |
| **Adobe Premiere Pro (25.6 / 26.x)** | **Text-Based Editing** (staple), **Media Intelligence** (on-device visual semantic search + exact transcript/metadata search), **Enhance Speech**, **Generative Extend** (short boundary repair; excluded from visual/transcript search). | **No official local MCP yet.** Previewed at Adobe MAX (Nov 10, 2026); private beta targeted **early 2027**. Built-in **Premiere AI Assistant** is in public beta (Firefly credits; Adobe advises against client work). | Community CEP/UXP bridges (`leancoderkavy/premiere-pro-mcp`, `CaYatur/PremiereProMCP`, `stxss/premiere-mcp`) plus commercial panels (**Filmit**, **EditAssist**). **Hard limits:** CEP relies on fragile undocumented QE DOM (`app.enableQE()`); 400+ tool schemas bloat context; UXP still lacks APIs like Time Remapping (26.3). CEP Marketplace closes Dec 2027; disabled by default Dec 2028. **Pragmatic path:** `FCP7 XML (xmeml)` handoff or native plugins (**FireCut**, **AutoPod**, **Jumper**). |
| **Adobe After Effects (2024–2026)** | Native Roto Brush, Content-Aware Fill; no native agent. | **No official local MCP yet** (slated for 2027 private beta). | Community ExtendScript bridges: **[Dakkshin/after-effects-mcp](https://github.com/Dakkshin/after-effects-mcp)** (~780–890 stars), **[@kumoproductions/mcp-aftereffects](https://github.com/kumoproductions/mcp-aftereffects)** (atomic undo, PNG preview, `AE_MCP_READONLY`), **Filmit** (35 AE actions + frame render). **Risks:** Modal dialogs freeze bridges; timeouts can still leave side effects; tool "success" doesn't guarantee visual change. |
| **Final Cut Pro (11 / 12)** | **Magnetic Mask**, **Transcribe to Captions** (Apple Silicon + Sequoia+), **Transcript Search**, **Visual Search**, **Beat Detection**, **Smart Conform**. Local Neural Engine processing. | **No editing scripting API.** Official programmatic interface is **FCPXML** via Apple Events. | **[DareDev256/fcp-mcp-server](https://github.com/DareDev256/fcp-mcp-server)** (v0.40, 15 grouped tools, filmstrip-per-cut verification, sha256 journal) and **[Bouliw/fcpxml-roughcut](https://github.com/Bouliw/fcpxml-roughcut)** (DTD-validated FCPXML 1.13). UI-scripting MCPs (AppleScript/System Events) are fragile. Trap: direct still image refs in FCPXML can crash FCP (convert to `.mov`). |
| **Descript + Underlord** | Document-style transcript editing, retake/filler removal, **Studio Sound**, captions, highlight clips, **Underlord** conversational co-editor. | **First-party hosted MCP** (`https://api.descript.com/v2/mcp`, OAuth) + Claude Code plugin (`descriptinc/descript-mcp`). | Clean high-level agentic tools (`search_drive`, `import_media`, `prompt_project_agent`, `wait_for_job`, `publish_project`). **Gotchas:** Dual billing (LLM tokens + Descript AI credits/media minutes); single-Drive scope per OAuth session; must publish to cloud to download/share; weak for heavy B-roll/color/cinematic finishing. |

---

## 3. Open-Source Projects, Skills (`SKILL.md`), and Commercial Tools

### A. Open-Source Agentic Editors, Skills & CLIs
| Project | Category | How It Works | Verification / Guardrails | Maturity Verdict |
| :--- | :--- | :--- | :--- | :--- |
| **[browser-use/video-use](https://github.com/browser-use/video-use)** (~31k stars) | Claude Code / Codex Skill | ElevenLabs Scribe word-level ASR → `takes_packed.md` → LLM writes `edl.json` → FFmpeg segment extract, `-c copy` concat, alpha overlays, subtitles last. | **`timeline_view`** (filmstrip + waveform PNG at every cut ±1.5s), `ebur128` loudness, optional critic subagent, max 3 passes. | **Battle-tested** for talking heads, demos, and launch videos. |
| **[remotion-dev/skills](https://www.remotion.dev/docs/ai/skills)** (Official) | 14 Agent Skills (`npx skills add remotion-dev/skills`) | Teaches Claude Code / Codex Remotion architecture, springs, typography, captions, and `/remotion-render` (including **OTIO export**). | Alpha-channel verification checks; Remotion Studio live preview. | **Battle-tested** standard for React-based motion graphics. |
| **[HyperFrames](https://github.com/heygen-com/hyperframes)** (HeyGen, Apache 2.0) | Agent-native HTML/GSAP video engine | Renders HTML/CSS/GSAP animations to MP4/MOV/WebM; ships `talking-head-recut` skill to overlay cards on untouched live footage. | Built-in `lint`, `validate`, and frame snapshot commands. | **Strong & rapidly adopted** lightweight alternative to Remotion. |
| **[Bouliw/fcpxml-roughcut](https://github.com/Bouliw/fcpxml-roughcut)** | Mac app + Python + Claude Code / Local LLM | `whisper.cpp` large-v3-turbo, noise-floor pause detection, LLM sentence selection, `script_align.py`, outputs FCPXML 1.13 + ProRes/HEVC alpha captions. | **Best-in-class guardrails:** `xmllint` against FCP's own DTD; `verify_edit.py` **re-transcribes output** (≤3 rounds); failed hesitation cuts stay intact. | **Small community, gold-standard engineering pattern.** |
| **[DareDev256/fcp-mcp-server](https://github.com/DareDev256/fcp-mcp-server)** (~183 stars) | FCPXML MCP Server | 15 grouped tools (111 ops); reads FCPXML 1.8–1.14, exports FCPXML 1.9 (Resolve) & xmeml v5 (Premiere/Avid); librosa beats + FFmpeg silence. | `preview.look` filmstrip per cut; sha256 write journal with undo; `deliver` gate refuses unreviewed cuts. | **Strong** FCPXML-native agent server. |
| **[bradautomates/claude-video](https://github.com/bradautomates/claude-video)** (~22.9k stars) | Perception Skill | Extracts scene-change keyframes + 16×16 perceptual dedup + transcript; dynamic 30–100 frame budget (up to 2fps in focused windows). | Lets non-video LLMs inspect footage visually (independent frames; no native temporal reasoning). | **Widely used** utility skill for video inspection. |
| **[OpenMontage](https://github.com/calesthio/OpenMontage)** (~86.8k stars, AGPL) | Multi-pipeline Skill Suite | 12 structured skill pipelines where your coding assistant orchestrates Remotion, HyperFrames, and FFmpeg with human checkpoints. | `ffprobe`, frame sampling, audio level, and subtitle checks. | **Broad** (leans toward stock/generative montages, includes doc-montage pipeline). |
| **[MakeMyClip/editor](https://github.com/MakeMyClip/editor)** (~96 stars) | TS CLI + MCP + Web UI | `whisper.cpp`, silence cutting, `remove-retakes` (repeated phrases), `cut-words`; exports FCPXML 1.10, xmeml, MP4. | Op-log undo/redo; `check` flags clipped words via contact sheet; Zod validation. | **Early / pre-1.0** (not tuned for >30 min runtimes). |
| **[KyaniteLabs/kinocut](https://github.com/KyaniteLabs/kinocut)** (~306 stars, v2.2.0) | Guardrailed FFmpeg MCP/CLI | 18 default tools (206+ full); deterministic cutting, resizing, loudness, SRT. Explicitly does *not* pick editorial moments. | Pre-validation, black-frame/silence/loudness gates, Video Receipt, C2PA signing. | **Solid** deterministic execution layer. |
| **[auto-editor](https://github.com/WyattBlue/auto-editor)** (~6k stars) | Non-agentic CLI | Ultra-fast silence/motion cutting; exports Premiere/Resolve/FCP XML, CMX 3600 EDL, MP4. | Deterministic DSP; frequently invoked *as a tool* by AI agents. | **Battle-tested** workhorse. |

### B. Commercial Production Staples & Specialized AI Assistants
- **Rough Cuts & Retakes:** **Gling** (standalone talking-head pre-processor → XML export to Premiere/Resolve/FCP), **FireCut** (in-NLE plugin for Premiere & Resolve: silence, retakes, zooms, chapters, multicam), **TimeBolt / Recut** (fast dead-air trimming + XML/extension handoff), **Descript + Underlord** (all-in-one text-based editor).
- **Multicam Podcasts:** **AutoPod** (Premiere plugin, up to 10 cameras/mics, speaker-led switching — still beats open-source agents), **DaVinci Resolve AI Multicam SmartSwitch**, **Riverside** (clean separate local participant tracks for remote podcasts).
- **Semantic Footage Search & Indexing:** **Jumper** (Witchcraft Software — local visual, transcript, and face search inside Premiere/Resolve/FCP + **Jumper MCP server** returning only metadata/timecodes to agents), **Cutsio** (upstream indexing & selects), **TwelveLabs** (cloud video-native Marengo/Pegasus API + MCP/Claude Code plugin for huge archives).
- **Documentary / Interview Assembly:** **Eddie AI** (conversational assistant editor for thematic stringouts, interview rough cuts, V2 B-roll layering, and NLE round-trip; added "plan first" & Resolve Studio Workflow Integration panel in Oct 2026).
- **Repurposing & Collaboration:** **OpusClip** (candidate vertical shorts + reframing — treat "virality scores" skeptically and verify crop/context), **Frame.io** (industry-standard timestamped review/VFX approval layer, e.g., used on Sundance 2025 feature *Plainclothes*).

---

## 4. Stage-by-Stage Proven Workflows

### Stage 1: Ingest, Indexing & Semantic Search
* **The Bottleneck:** Hours of unlogged A-roll, B-roll, and screen recordings.
* **Proven Pattern:**
  1. Preserve original camera/audio files with stable IDs and timecode; generate proxies if 4K/RAW.
  2. **Transcribe verbatim with word-level timestamps** and cache the output locally.
     * *Critical Gotcha (ASR is load-bearing):* Standard Whisper silently drops filler words and hallucinates text during trailing silence (creators have reported 18-second drops). Use **ElevenLabs Scribe** (word-level + diarization + audio events, though still ±50–100ms drift), **CrisperWhisper** (preserves `[UM]`/`[UH]` verbatim), or **WhisperX** (forced alignment: 93.2% vs 85.4% timestamp precision at 200ms).
  3. **Index visuals separately:** Use **Jumper** (local, private, integrates via NLE panel + MCP), **Premiere Media Intelligence** (on-device), **FCP Visual Search** (Apple Silicon), or **TwelveLabs / Gemini API** (`media_processing="AGENTIC"` cuts long-form video token cost by up to 88%) for large archives.
  4. **Pack transcripts for the LLM:** Convert verbose JSON into compact phrase lines (`[002.52-005.36] S0 ...`), cutting token usage by ~10× while keeping word-level JSON on disk for deterministic cut snapping.

---

### Stage 2: Rough Cuts, Retake Removal & Retention Critique
* **Silence-Based vs. Meaning-Based Cutting:**
  * Silence removers (`auto-editor`, TimeBolt, Recut, `silencedetect`) cannot remove retakes because a bad take *is* speech.
  * Meaning-based cutting (Gling, Descript Underlord, `video-use`, `fcpxml-roughcut`, Eddie AI) compares repeated phrases or aligns speech to a script to pick the cleanest take.
  * *Known Failure Mode:* Deliberate rhetorical repetition for emphasis gets falsely deleted as a "retake" (reported by creators using Underlord and Gling). Always review deleted segments or export non-destructively to an NLE.
* **Frame-Safe Cutting Rules (Learned the Hard Way):**
  * Pad cut edges by **30–200ms** and snap to word boundaries/waveform valleys.
  * Apply **30ms audio crossfades** at every cut to prevent clicks/pops.
  * Cut **audio and video on the exact same frame** (splitting them separately caused 2-frame lip-sync drift in real Claude Code runs).
* **The Agentic Retention Audit Loop (Growing 2026 Pattern):**
  * After rough assembly, creators export a low-res proxy + transcript and run a **Critic Agent** (often Gemini for visual monotony + Claude for script/hook structure) prompted strictly to find drop-off risks:
    1. *Hook (0:00–0:30):* Throat-clearing, slow intros, delayed payoff.
    2. *Cognitive Load / Redundancy:* Repeated explanations or tangents.
    3. *Pattern Interrupt Deficits:* Static shots >20–30s needing B-roll, zooms, or a graphic.
  * Output is a timestamped JSON critique—never blind auto-edits—approved by the creator before applying cuts.
* **Measured Self-Verification (Separating Real Pipelines from Toys):**
  * Never trust an LLM saying *"the edit looks good."* Real workflows enforce:
    1. `ffprobe` duration vs. expected EDL duration,
    2. Boundary **filmstrip + audio waveform PNGs** rendered at every cut (±1.5s) to catch flash frames, audio spikes, and occluded captions,
    3. **Re-transcribing the rendered cut** and diffing words against intended script (`fcpxml-roughcut`),
    4. Capping agent self-correction at **≤3 passes** before escalating to a human.

---

### Stage 3: Motion Graphics, Overlays & Captions on Real Footage
Creators increasingly bypass manual keyframing in After Effects for structured, repeatable overlays by combining coding agents with programmatic video frameworks:

| Engine | Best Use Case on Real Footage | Mental Model | Alpha Export for NLEs |
| :--- | :--- | :--- | :--- |
| **Remotion** | UI mockups, data charts, lower thirds, callout cards, dynamic channel templates. Best AI ecosystem (`remotion-dev/skills`). | React (`useCurrentFrame()`, CSS/Tailwind, DOM) | `npx remotion render Comp out.mov --codec=prores --prores-profile=4444 --image-format=png --pixel-format=yuva444p10le` |
| **Motion Canvas** | Technical/coding tutorials, line-by-line code diffs, software architecture diagrams synced to audio waveform. | TypeScript generator functions (`yield*`) on HTML5 Canvas | Transparent PNG sequence / WebM / ProRes conversion |
| **HyperFrames** | Fast agent-generated HTML/GSAP lower thirds and cards overlaid on talking heads (`talking-head-recut` skill). | HTML/CSS + GSAP timeline | `npx hyperframes render . --format webm` (VP9 alpha) |
| **Manim** | Math equations, algorithms, data structures (3Blue1Brown style). | Python scene objects | `manim --transparent` |
| **After Effects (+ MCP/ExtendScript)** | Organic 3D, camera tracking, complex compositing, motion blur/particles, broadcast-grade brand design. | Layers + Graph Editor + ExtendScript | Native ProRes 4444 / Dynamic Link |

**Proven Production Rules for Agentic Graphics:**
* **Word-Synced Timing Formula:** Compute `overlay_start = payoff_word_timestamp - reveal_duration` so the graphic lands cleanly on the exact spoken word. Hold the final state ≥1 second. Avoid linear easing; never animate two unrelated elements simultaneously.
* **The XML Trap:** Styled captions, Remotion components, and custom overlays **do not transfer as editable items** via FCPXML/xmeml into Premiere/Resolve/FCP. Render them as **ProRes 4444 alpha `.mov`** clips and drop them on **Track V2** above A-roll (or composite via FFmpeg with `setpts=PTS-STARTPTS+T/TB`, burning subtitles **last**).
* **Technical Gotchas:**
  * *WebM VP9 Alpha in FFmpeg:* You must pass `-c:v libvpx-vp9` **before** `-i overlay.webm`, otherwise FFmpeg silently drops the alpha channel.
  * *Silent Font Fallback:* Assert `document.fonts.check(...)` before rendering (or pass explicit font file paths to PIL/Canvas) so missing fonts don't ruin a batch render.
  * *Quality Ceiling:* Programmatic agent graphics are **fast, clean, and functional** for YouTube explainers and tutorials, but still fall short of bespoke broadcast motion design.

---

### Stage 4: Audio Cleanup, Mixing & Sound Design
Working editors unanimously cite audio as the **highest-reliability, highest-ROI AI stage**—provided you don't over-process voices into robotic artifacts.

**The Proven 5-Step Audio Chain:**
1. **Capture & Preserve Originals:** Close mic first; always work from isolated per-speaker stems, never a pre-baked stereo mix.
2. **Surgical Restoration / Voice Isolation:**
   * *In-NLE / DAW Local Plugins (preferred for control & zero upload wait):* **Supertone Clear (Antinode Clear)**, **Accentize dxRevive Pro**, **iZotope RX** (Dialogue Isolate + spectral de-click/de-rustle).
   * *One-Click Cloud Rescue (remote guests / phone audio):* **Adobe Podcast Enhance Speech v2** (dial back mix strength so voices don't sound synthetic), **Descript Studio Sound**, **ElevenLabs Voice Isolator**.
   * *Headless / CLI Pipelines:* **DeepFilterNet** (open-source local neural denoiser; note: stronger on steady noise than heavy room reverb).
3. **Preserve Natural Humanity:** Keep subtle breaths and natural room tone (especially in short films so a visible room doesn't sound like an anechoic chamber). Always add short fades at edits.
4. **Automated Leveling & Mixing:**
   * **Auphonic** (web, desktop multitrack, or Resolve integration — adaptive leveler + loudness targeting),
   * **DaVinci Resolve Fairlight AI Audio Assistant** (solid starting mix across dialogue/music/SFX, then manually inspect transitions),
   * **FFmpeg two-pass `loudnorm`** for automated delivery targeting platform specs (e.g., **−14 LUFS** YouTube, **−16 LUFS** stereo podcasts, True Peak ≤ −1 dBTP) — always verify with `ebur128`.
5. **Music, Stems & Sound Effects:**
   * *Music Ducking & Adaptation:* Sidechain/automate separate music tracks rather than separating baked mixes. **Epidemic Sound Adapt** modifies licensed stems directly. For rescue stem separation, **LALAL.AI** or **Demucs** *(caveat: Meta archived the original Demucs repo in Jan 2025)*.
   * *AI SFX & Patching:* **ElevenLabs SFX** (and Oct 2026 **Instant Soundtracks** video-to-audio beta) for whooshes, risers, UI pops, and temp film foley; **ElevenLabs voice cloning** selectively to patch a single flubbed word/name with consent.

---

### Stage 5: Thumbnails & Packaging Without "AI Slop"
Top creators in 2025–2026 explicitly reject raw one-shot AI thumbnails (which audiences immediately clock as low-trust slop; notably, MrBeast's Viewstats scrapped its AI thumbnail generator in June 2025 after creator backlash). Instead, the proven workflow is **Hybrid Compositing**:

1. **Packaging & Outlier Research:** Draft 3–5 curiosity-gap title/visual promises tied truthfully to the video. Use **1of10** or **Viewstats analytics** (and custom LLM/MCP briefs linked to channel history) to study format outliers.
2. **Authentic Source Capture:** Pull sharp frames directly from the raw 4K footage or shoot dedicated stills of the real creator face, product, or UI.
3. **Bounded AI Asset Generation & Editing:**
   * **Nano Banana (Google Gemini Image models):** Widely favored by creators for **high text accuracy (~94%)**, fast reference-photo likeness editing, and conversational in-painting (*"swap background to dark studio, add warm rim light"*).
   * **GPT Image / Photoshop Generative Fill:** Background extension, object removal, prop generation, and lighting cleanup.
   * **Flux + Custom Face LoRA (ComfyUI / cloud):** Used by high-volume creators who need consistent facial likeness across recurring stylized concepts—requires upfront photo curation and likeness QA.
4. **Layer-Based Finishing & Mobile Safe-Zone QA:**
   * Composite authentic face + crisp UI/product + typography (≤3–4 bold words) in **Photoshop** or **Figma** (emerging **Figma MCP + Photoshop MCP** pipelines automate layout templates and `.psd` assembly, governed by a `THUMBNAIL.md` stylebook).
   * Check **YouTube UI safe zones** (avoid the bottom-right timestamp badge and progress bar) and run the **200px smartphone readability test** in light/dark feed simulators.
5. **Data-Driven Selection:** Upload up to **3 title + thumbnail combinations** to **YouTube's native Test & Compare (A/B testing)**, which optimizes for **watch time share** rather than raw clickbait CTR.

---

## 5. Three Production Playbooks by Video Format

### Playbook A: Talking-Head YouTube & Video Podcasts
* **Goal:** Turn 45–90 minutes of raw recording with false starts into a tight 12–20 minute video + shorts in under an hour of operator time.
* **Proven Commercial Stack:** Record isolated mics (**Riverside** for remote) → **Gling** (or **FireCut** inside Premiere/Resolve, or **Descript + Underlord** if staying doc-first) for retake/silence removal → **AutoPod** or **Resolve SmartSwitch** for multicam → **Supertone Clear / Adobe Podcast v2 + Auphonic** for audio → **Premiere / Resolve** for pacing & color → **OpusClip** for candidate vertical shorts.
* **Proven Agentic / Developer Stack:** `whisper.cpp` / ElevenLabs Scribe → **Claude Code + `video-use` (or `fcpxml-roughcut`)** writes `edl.json` → human approves cut plan → deterministic export to **FCPXML / xmeml** + **Remotion / HyperFrames** ProRes 4444 alpha callout cards on V2 → measured QC (boundary filmstrips + `ebur128`) → quick human polish in Resolve/Premiere.

### Playbook B: Technical Tutorials & Screen Recordings
* **Goal:** Crisp IDE/UI zoom choreography, clean voiceover, accurate code/architecture animations, Git-versionable assets.
* **Proven Stack:**
  1. **Capture:** **Screen Studio** (auto smooth cursor, click zooms, clean framing) + isolated microphone track.
  2. **Rough Cut:** Local Whisper/Scribe transcript → Claude Code / Gling / TimeBolt strips dead air (>1.0–1.2s) and retakes.
  3. **Graphics & Diagrams (Video-as-Code):**
     * **Motion Canvas** for step-by-step code diffs and architecture flows synced to voiceover,
     * **Remotion + `remotion-dev/skills`** (driven by Claude Code) for UI callouts, keystroke badges (`Cmd+K`), and data charts,
     * **Manim** (generated/iterated by Claude Code) for algorithms/math.
  4. **Composite & Verify:** Export graphics with alpha channel, composite over Screen Studio footage in Resolve/Premiere/FFmpeg, preview in Remotion Studio / boundary filmstrips, normalize to −14 LUFS.

### Playbook C: Documentaries & Short Films (Narrative)
* **Goal:** Slash assistant-editor drudgery (logging, stringouts, rotoscoping, temp sound) while keeping **100% of performance, rhythm, and ethical editorial control human**.
* **Documentary Workflow:**
  1. Ingest with strict reel/timecode hygiene + proxies.
  2. Transcribe all interviews (fix proper nouns/speakers) + index B-roll visually via **Jumper** (local), **Premiere Media Intelligence**, **FCP Visual Search**, or **TwelveLabs / Gemini**.
  3. Build a **paper edit** using an LLM or **Eddie AI** with strict rules: *exact verbatim quotes + source timecodes only—never paraphrase*, and always listen before/after every soundbite to protect speaker intent.
  4. Export editable stringout/multicam sequence to Premiere / Resolve / Avid / FCP; finish structure, music, and pacing by hand.
* **Short Film / Scripted Workflow:**
  1. Sync dailies with full scene/slate/take metadata.
  2. Use **DaVinci Resolve Studio AI IntelliScript** (or script-alignment scripts) to assemble a rough line-script stringout—*never* auto-delete pauses or mechanically pick the "cleanest" line, because hesitations and broken reads are often the best acting.
  3. Use **Resolve Magic Mask v2** or **FCP Magnetic Mask** for rapid isolation/color masks, and **Nuke CopyCat** / selective cleanup for VFX prep (always artist-reviewed for edge/temporal stability).
  4. Use **ElevenLabs SFX** / licensed stems for *temp* sound design only; replace with location-accurate foley and dialogue-respecting **iZotope RX / dxRevive** cleanup (preserving real room tone).
  5. Use **Frame.io** for timestamped director/VFX review and **Resolve Studio 21.1 native MCP** for batch finishing chores (LUT application, marker CSVs, proxy/ProRes/H.265 batch renders, delivery spec checks).

---

## 6. Candid Maturity Matrix: Battle-Tested vs. Experimental (Dec 2026)

| Maturity Tier | Capabilities & Tools |
| :--- | :--- |
| **Battle-Tested (Ship Daily Now)** | • Verbatim ASR → transcript-based rough cuts & silence/filler removal (Premiere TBE, Descript, Gling, FireCut, `auto-editor`, `video-use`)<br>• Non-destructive `FCPXML` / `xmeml` handoff into Resolve, Premiere, or FCP<br>• Local semantic footage search (Jumper, Premiere Media Intelligence, FCP Visual Search)<br>• Neural dialogue cleanup & automated loudness (iZotope RX, Supertone Clear, dxRevive, Adobe Podcast v2, Auphonic, FFmpeg `loudnorm`)<br>• Multicam podcast first-pass switching (AutoPod, Resolve SmartSwitch)<br>• Code-rendered alpha overlays (Remotion + official skills, HyperFrames, Motion Canvas, Manim → ProRes 4444)<br>• Hybrid thumbnail compositing (real photo + Nano Banana / Generative Fill + Photoshop/Figma + YouTube A/B testing)<br>• Resolve Studio 21.1 MCP for *assistant-editor/finishing chores* (renders, LUTs, markers, delivery specs) |
| **Works With Guardrails (Needs Verification)** | • LLM meaning-based best-take selection across many takes (must check for deleted intentional emphasis)<br>• Gemini native video / TwelveLabs for long-form selects & macro retention audits<br>• `samuelgursky/davinci-resolve-mcp` for fresh timeline assembly from source ranges<br>• Descript hosted MCP (`api.descript.com/v2/mcp`) for automated Underlord pipelines<br>• Vision-model self-checks (must pair with measured boundary filmstrips, `ebur128`, and re-transcription diffs)<br>• Flux custom face LoRAs for recurring creator thumbnails |
| **Fragile / Experimental (Avoid for Client Deadlines)** | • Live interactive trimming/razoring of existing Resolve timelines via MCP (API literally lacks trim/razor/move)<br>• Multi-agent concurrent writes to one Resolve instance (global timeline race condition)<br>• Community Premiere Pro / After Effects MCP bridges (QE DOM churn, modal freezes, 400+ untested tools)<br>• Adobe Premiere in-app AI Assistant (public beta) & Adobe local MCP (not shipping until 2027)<br>• Vision models doing frame-accurate B-roll placement (VEBench 0.11 temporal IoU)<br>• Fully autonomous one-click "raw footage → finished short film" editing (fails on rhythm, subtext, and facial performance) |

---

## 7. Recommended Starting Stack (If You Are Building Today)

1. **For a Creator / Video Team Wanting Immediate Speed (Zero Custom Code):**
   * Start with your NLE's native AI (**Resolve Studio 20/21.1** or **Premiere Pro 26**): native transcription, Media Intelligence / IntelliSearch, Magic Mask, and local audio plugins (**Supertone Clear** or **dxRevive** + **Auphonic**).
   * Add **Gling** or **FireCut** for talking-head rough cuts, **AutoPod** for multicam podcasts, and **Jumper** once your B-roll archive grows past a few hundred gigabytes.
2. **For a Developer / Technical Creator Building an Agentic Pipeline:**
   * **ASR:** ElevenLabs Scribe (API) or **CrisperWhisper / WhisperX** (local), cached per clip.
   * **Orchestrator:** Claude Code or Codex with **Remotion official skills** (`npx skills add remotion-dev/skills`) and the **`video-use` / `fcpxml-roughcut` architecture** (packed phrase transcript → approved plan → `edl.json` → deterministic Python/TS frame math).
   * **Outputs:** Always dual-emit an FFmpeg preview AND a DTD-validated **FCPXML / xmeml** timeline + **ProRes 4444 alpha** overlays for final polish in Resolve/Premiere/FCP.
   * **QC Gate:** Never skip boundary filmstrip + waveform PNGs, `ebur128` loudness verification, and one human watch-through before publishing.
   * **NLE MCP:** Use **DaVinci Resolve Studio 21.1 native MCP** (or `samuelgursky/davinci-resolve-mcp`) strictly as a **finishing & media-ops layer**—not as the place where editorial cuts are decided.
