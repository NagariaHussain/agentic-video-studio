---
name: editing-storytelling
description: Video editing craft and storytelling techniques for technical YouTube, screencasts, and talking-head videos — hiding jump cuts (punch-in/axial cuts, J/L cuts, lead room), guiding viewer focus (region zoom, speed-ramps, pattern interrupts), and structuring retention-first narratives (cold opens, open loops, But/Therefore pacing, radio cuts).
---

# Video Editing & Storytelling Craft Skill

Load this skill when designing an edit plan (`work/edl.json`), reviewing pacing/retention, or deciding how to make cuts, layouts, and narrative transitions feel intentional and watchable.

---

## 1. Hiding & Smoothing Cuts

- **Punch-In / Punch-Out (Axial Cut):**
  Instantly change camera scale right on a jump cut between consecutive same-layout shots (e.g., toggling `zoom` between `1.00` and `1.11–1.16` on `talking_head` or `pip`). Because the cut changes shot size along the camera axis (satisfying the perceptual principle behind the **30-degree rule**), the viewer's brain reads it as an intentional reframing or multi-cam switch rather than a glitchy jump cut.
  - Reset cleanly to `1.00` whenever the layout itself changes (`talking_head` ↔ `pip` ↔ `screen_only`), since the layout switch already hides the cut.
  - Keep `screen_only` at `1.00` unless intentionally zooming into a UI region.
- **Lead Room / Eyeline Placement & Flipped Right-Side PiP Pattern:**
  Position the talking-head PiP or split pane so the speaker's gaze looks **inward toward the screen UI**, never off the outer edge of the frame (e.g., if the speaker looks right toward their monitor, place PiP on the **bottom-left** so their eyes point into the content).
  - **PiP by Default (`screen_only` is the minority):** Keep PiP visible through the majority of screen demonstrations to maintain audience connection; switch to `screen_only` sparingly when dense UI requires full-canvas visibility (e.g., mobile preview / full-page details), then return to PiP.
  - **Bottom-Right Flipped Override:** When active UI sits in the bottom-left corner behind the PiP (e.g., typing a prompt or left sidebar), shift the PiP card to **bottom-right with `hflip`** so the speaker's eyeline still leads inward toward the screen, then return to bottom-left once finished.
  - **Animated PiP Transitions:** Ease the PiP card smoothly in and out (fast `ease-out` entrance / exit, ~220–280ms) rather than hard-popping it in and out of existence.
- **Verbal Filler Trimming (Speaker Habit):**
  Watch for repeated verbal tics (such as frequent `"right?"` / `"right"` endings) and trim redundant occurrences cleanly wherever word boundaries allow without clipping speech.
- **Default Slow Fade-to-Black Outro:**
  Always conclude the final cut with a slow, deliberate fade-to-black (1.2–1.5s video + audio fade-out) as the channel default outro.
- **J-Cuts & L-Cuts (Split Edits):**
  Offset audio and video boundaries by `0.3–0.6s` on major scene changes so cuts feel invisible:
  - **J-Cut:** Start the *next* clip's audio slightly before the visual cuts (e.g., hear *"Let's look at the prototype"* on talking-head, cut to screen right on *"prototype"*).
  - **L-Cut:** Let the *previous* clip's audio trail briefly over the new shot (great for lingering on a UI reaction or smile while entering the next beat).
- **Cutting on Action (Match on Action):**
  Switch between talking-head and screen mid-motion—right as a click, scroll, modal open, or hand gesture occurs. Motion pulls the viewer's eye straight across the edit.
- **Pattern Interrupts:**
  Change *something* visually every ~15–45 seconds—alternate `talking_head` ↔ `pip` ↔ `screen_only`, punch in, insert an explainer card, or zoom into code. Resets attention and hides edits naturally.
- **Micro Crossfades & Room Tone:**
  Apply `15–30ms` audio edge fades at every cut (and keep consistent room tone) to eliminate digital clicks and harsh "vacuum" silence drops between sentences.

---

## 2. Guiding the Viewer's Eye (Screencasts & UI)

- **Slow Creep (Micro Push-In):**
  Slowly animate scale from `100% → 105%` over `5–10s` during a key talking-head point to build subtle focus and momentum without a hard cut.
- **Spotlight / Region Zoom-In:**
  Zoom smoothly into the exact button, terminal line, or diff being discussed instead of forcing viewers to squint at full-screen 1080p UI, then pull back out once the point lands.
- **Dim & Highlight:**
  Darken (`30–50%` opacity) or subtly blur the surrounding screen while keeping one active panel or code block sharp so the viewer never hunts for where to look.
- **Eased Speed-Ramps:**
  Ramp smoothly into `1.5x–2.5x` during repetitive typing, file scrolling, or short agent waits—and return to `1.0x` right before the payoff appears. Never silently delete active screen demonstrations without inspecting them first.
- **Eye-Trace Matching:**
  When cutting between views, try to align the next focal point near where the viewer was already looking so their eyes don't dart across the frame.
- **Clean Framing & Edge Cropping:**
  Trim distracting outer desktop wallpaper borders (`16:9` browser crop or native `4:3` recording for a `74/26` bento split) and horizontally crop talking-head PiPs to compact `4:5` or `1:1` rectangles with crisp architectural corners (`r=6–14px` @ 1080p) and subtle frosted glass / shadow separation.

---

## 3. Storytelling & Retention Structure

- **Result-First Cold Open (*In Medias Res*):**
  Open with a `5–10s` glimpse of the finished prototype, demo, or biggest payoff *before* the channel intro. Earning curiosity upfront eliminates *"Hello everyone, welcome back..."* drop-off.
- **Open Loops (Zeigarnik Effect):**
  Tease an upcoming payoff early (*"In a minute I'll show how drawing one rectangle fixed all three layouts automatically"*) before resolving it later—keeps viewers invested through necessary setup beats.
- **"But / Therefore" Pacing (Not "And Then"):**
  Connect beats causally instead of running a flat feature checklist:
  - Weak: *"First we look at Frappe UI, and then Sketch, and then MCP, and then a demo."*
  - Strong: *"Normally you'd mock this in Figma, **but** agents can generate real code faster—**therefore** Frappe built Sketch..."*
- **The Radio Cut (Audio-First Edit):**
  Verify the rough cut on transcript/audio alone first. If the spoken story flows cleanly like a tight podcast with zero rambling, retakes, or dead loops, visuals will elevate it effortlessly.
- **Earned Pauses (Dynamic Rhythm):**
  Cut dead air aggressively during routine setup, but preserve a deliberate `0.4–0.7s` beat right after a key insight, reveal, or joke so the moment actually lands.
- **The Music Drop:**
  When using a subtle background bed, dropping music cleanly to silence right before a surprise or key takeaway creates instant emphasis—often stronger than any sound effect.

---

## 4. Quick Mapping to This Studio Pipeline

| Technique | How to Apply in `work/edl.json` / Pipeline |
|---|---|
| **Punch-in / Axial cut** | Alternate `"zoom": 1.0` ↔ `1.12` on consecutive `talking_head` cuts (`1.0` ↔ `1.11` on `pip`) |
| **Lead room** | Match `brand.json` `pip.corner` (`bottom-left` when gaze points right) |
| **Pattern interrupt** | Rotate `layout` (`talking_head`, `pip`, `screen_only`, `split`) every 15–45s |
| **Speed-ramp** | Set `"speed": 1.5`–`2.0` on long `[SILENT_ACTION]` UI demos instead of cutting |
| **Micro audio fades** | `brand.json` `audio.cut_fade_ms`: `15–30` |
| **Radio cut** | Edit `work/takes_packed.md` + `work/words.json` to 0 mid-word clips before rendering |
| **Bento zero-crop capture** | Record screen in `4:3` (`1440×1080` @ 1× or `2880×2160` @ 2×) for `74/26`–`75/25` splits |
