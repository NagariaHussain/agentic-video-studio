---
name: editing-storytelling
description: Use for every video edit, revision, and editorial review in this studio. Covers prioritized storytelling, deduplication, dialogue micro-hygiene, cognitive-mode layout, proactive B-roll, framing, and playback review.
---

# Video Editing & Storytelling Craft Skill

**Required for every edit, including small feedback fixes.** Apply these priorities in order (P0 → P4) when building the first cut and when revising, then verify the rendered sequence in context. Use [screencast-editor](../screencast-editor/SKILL.md) for the EDL schema, silent-action review, rendering guardrails, and versioned QC workflow.

---

## P0 — Story Continuity, Visual Truth & Whole-Video Deduplication

Before micro-trimming, make the macro arc tight, truthful, and non-repetitive:

1. **Keep the reason, judgment, and payoff.** For every substantial omission of speech, note what disappears in the edit notes. Check discarded takes for a unique motivation, comparison, or discovery. Keep the shortest complete setup that explains the next action, plus what surprised the presenter and why a result worked or failed.
2. **Deduplicate repeated setup rituals across the whole video.** Scan the full outline before locking the EDL. If the same ritual happens twice (e.g., logging into Tailscale mid-setup and again during final machine approval), keep the instance with the richest narrative context and cut the redundant detour completely.
3. **Skip ritual navigation and loading flashes (Click-to-Result).** Never make viewers watch URL typing, address-bar autocomplete, blank screens, or white browser load flashes—especially for sites that will be linked in the description. Land directly on the **first fully-painted frame** of the destination UI. If narration begins slightly (`<0.7s`) before the page finishes painting, hold that first clean painted frame underneath live audio/PiP rather than showing a load flash.
4. **Enforce visual truth and clean joins.**
   - Never keep a line promising something on screen (*"you will be able to see your machine"*) if the UI has not rendered it yet.
   - Finish every thought: read the sentences on both sides of a join together (keep both halves of *"either… or…"*, the reason after *"because"*, and the explanation after a feature is named).
   - After cutting a detour, remove orphaned transition bridges (*"Yeah, I was showing you something"*) and verify that any *"this one"* or *"let's go back"* still has a clear referent.
5. **Handle agent waits intentionally.** Show the prompt, start of execution, meaningful progress, usable result, and evaluation. Inspect screen activity during waits to separate real progress from desktop swipes, private windows, or idle waiting. When skipping a long wait would make completion feel instantaneous, signal the time skip with a short [interlude](../hyperframes-graphics/SKILL.md); routine loads need only a direct cut.

---

## P1 — Dialogue Micro-Hygiene & Voice-Dictation Editing

Do not rely solely on a coarse `>1.15s` silence splitter. Sweep the transcript word-by-word:

1. **Cut fumbles, fillers, and sub-second stalls.** Trim `"uh"`, `"um"`, excess `"right?"` / `"right"`, stray `"yeah"` / `"yup"`, repeated-word false starts (*"unlocks a lot, uh, unlocks a lot more"*), and sluggish `0.5–1.1s` mid-sentence stalls whenever the audio splice is clean without clipping adjacent words. Retain deliberate beats and meaningful reactions.
2. **Voice-dictated prompts (e.g., Wispr Flow).** Dictating a prompt creates two distinct phases:
   - *While speaking:* the screen is usually completely static—clean fillers, stutters, and thinking pauses aggressively (zero visual jump risk).
   - *Paste & submit:* the `1.5–3.5s` silent delay while dictated text appears and submits—`1.5×–2.0×` speed-ramp it so viewers see the prompt land without dead air.
3. **Separate productive screen action from thinking/hunting motion.** Pixel motion alone does not mean a moment should stay:
   - *Productive UI progress* (typing real input, scrolling results, meaningful clicks) → keep at `1.0×` if short (`<3s`) or `1.5×–2.0×` speed-ramp.
   - *Thinking / hunting motion* (mouse wandering after *"And then"*, clicking around hunting for a button, eye-shuffling waits, *"Nice. Cool."* pauses while deciding what to do next) → **cut**.
4. **Separate audio from picture for stray noises.** If useful silent screen action (such as typing) contains mic bumps, clicks, throat noise, or room spikes (`> -40 dB`), ramp-mute just the noise window with `20–30ms` fades rather than cutting the visual action.

---

## P2 — Cognitive-Mode Layout & Framing

Let **what the viewer needs to think about** drive the layout—not just whether an app window is open:

1. **Match layout to cognitive mode:**
   - **Active UI demonstration (`pip` by default):** Keep talking-head PiP on for the majority of live screen walkthroughs so viewers stay connected to the presenter.
   - **Conceptual step-back on a static screen (`talking_head`):** Whenever the screen is static or waiting and the presenter shifts from *clicking UI* to *teaching a concept, sharing an opinion, comparing options, or delivering a takeaway*, cut out to full **`talking_head`**, then return to `pip` when live UI resumes.
   - **Dense full-canvas UI (`screen_only` sparingly):** Drop PiP only when dense or full-width UI needs the entire canvas, and restore PiP as soon as the dense view ends.
   - **Small focal UI region (smooth screen zoom):** When the active UI occupies a small fraction of the 1080p frame (e.g., a phone mirroring window, tight modal, or key control), ease smoothly into a crisp zoomed framing (cubic ease-in/out) so the viewer never squints, then ease back out when done.
2. **PiP lead room, placement, and fixed scale:**
   - Place the PiP card so the presenter's gaze leads **inward toward the screen UI** (e.g., `bottom-left` when looking right toward the monitor).
   - Recheck the active UI after every app or view switch. If the `bottom-left` card covers a left sidebar, prompt box, or key panel, move PiP to `bottom-right` and mirror only the camera (`hflip`) to preserve inward gaze (or use an unobstructed upper corner if both lower corners are busy). Return to default once clear.
   - Keep the face crop fixed at `zoom: 1.0` across all PiP cuts, including mirrored right-side placements. Never punch in or out inside the PiP card.
   - Animate the whole PiP card smoothly on entry and exit (`~220–280ms` eased slide/fade), never hard-popping.
3. **Full-screen `talking_head` camera discipline:**
   - Default to straight cuts at the same framing (`zoom: 1.0`). Never alternate zoom automatically by cut number.
   - Reserve a punch-in/punch-out only for an obvious, distracting posture jump, and hold that framing through nearby trims (avoid wide → tight → wide reversals within ~10s). An optional subtle slow push (`100% → 105%` over `5–10s`) is reserved only for a single long, uninterrupted monologue beat—never to mask frequent cuts.
4. **Outro:** End every video with a slow **fade-to-black** (`1.2–1.5s` video + audio fade-out).

---

## P3 — Proactive Visual Proof & Forward-Mined B-Roll

Do not wait for review comments to break up long talking-head or static-screen stretches. Proactively insert visual support on pass 1 whenever the speaker:

1. **Explains a live workflow conceptually on `talking_head` → Forward-mined screen B-roll:** Pull `3–6s` of real full-screen footage from later in the same recording (e.g., switching models, tagging agents, running a tool) and overlay it silently over uninterrupted talking-head narration.
2. **Cites a concrete proof or metric** (e.g., GitHub star count) → Clean high-DPI dark-mode UI screenshot with a smooth spotlight/bullseye zoom onto the exact number.
3. **References a website or product** → Clean scrolling landing-page capture or Framework URL card.
4. **Introduces an acronym or technical jargon** (e.g., `OOM`) → Short Framework acronym-expansion graphic (`OOM → Out Of Memory`).
5. **Glances off-camera at notes or Excalidraw while explaining structure** → Replace the note-glancing stretch with a Framework title wipe or narrated diagram timed to each spoken example, keeping the diagram up through the final example before returning to camera.

Follow [hyperframes-graphics](../hyperframes-graphics/SKILL.md) for all graphic styling and timing.

---

## P4 — Rhythm, Transitions & Playback Craft

- **"But / Therefore" pacing:** Connect beats causally rather than as a flat *"and then… and then…"* list. Preserve brief earned pauses (`0.4–0.7s`) right after a punchline, reveal, or key insight so the moment lands.
- **J-Cuts & L-Cuts:** Offset audio and video by `0.3–0.6s` on major scene shifts when it smooths the transition.
- **Micro audio fades:** Apply `15–30ms` edge fades at every cut to prevent clicks and harsh vacuum drops.
- **Eye-trace matching & clean framing:** Align consecutive focal points where possible and avoid leaving distracting outer desktop clutter uncropped.
- **Listen without the picture:** Play edited joins at normal speed without watching video to catch unearned transitions, abrupt breaths, missing syllables, or stray words from neighboring takes.

---

## Quick Mapping to Pipeline Controls

| Priority / Technique | How to Apply in `work/edl.json` & Renderer |
|---|---|
| **P0 Deduplication & load flashes** | Drop duplicate setup beats; cut URL typing; use a short clean painted-frame hold if speech starts `<0.7s` before page paint |
| **P1 Dialogue & dictation** | Set word-verified boundaries from `work/words.json`; cut `"uh"`/`"um"`/`"right?"`/fumbles; `1.5×–2.0×` speed-ramp paste/submit beats; ramp-mute `>-40 dB` non-speech spikes |
| **P2 Cognitive-mode layout** | `pip` (default active UI), `pip_right` (mirrored when left UI active), `talking_head` (static-screen concepts/opinions), `screen_only` (sparingly), smooth eased screen zoom (small UI targets) |
| **P2 Camera scale** | Keep PiP at `zoom: 1.0` always; keep `talking_head` at `zoom: 1.0` straight cuts by default |
| **P3 Visual proof & B-roll** | Add `overlay_graphics` (Framework cards, UI proof zooms, acronym expansions, narrated diagrams) and `broll_clips` (forward-mined full-screen B-roll over continuous narration) |
| **P4 Polish** | `15–30ms` audio cut fades (`brand.json`); `1.2–1.5s` fade-to-black outro |
