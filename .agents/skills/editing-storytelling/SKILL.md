---
name: editing-storytelling
description: Video editing craft and storytelling techniques for technical YouTube, screencasts, and talking-head videos — hiding jump cuts (punch-in/axial cuts, J/L cuts, lead room), guiding viewer focus (region zoom, speed-ramps, pattern interrupts), and structuring retention-first narratives (cold opens, open loops, But/Therefore pacing, radio cuts).
---

# Video Editing & Storytelling Craft Skill

Load this skill when designing an edit plan (`work/edl.json`), reviewing pacing/retention, or deciding how to make cuts, layouts, and narrative transitions feel intentional and watchable.

---

## 1. Hiding & Smoothing Cuts

- **Full-screen talking head.** Default to straight cuts at the same framing. Watch the join at normal speed. Reserve a punch-in or punch-out for an obvious, distracting jump in posture or position. Hold the new framing through subsequent trims. Never alternate zoom automatically.
  - Review the surrounding ten seconds. If the shot goes wide → tight → wide or the reverse in that span, remove the quick reversal. Keep only the change that helps the most abrupt cut. A layout switch already provides a visual change.
- **PiP face camera.** Keep the same crop and `zoom: 1.0` across all PiP cuts, including mirrored right-side placements. Never punch in or out inside the card. You can still animate the whole card on entry and exit and zoom the screen independently to show UI details.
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
  When attention shifts, follow the subject with a layout change, an explainer card, or a closer view of the code. Avoid camera zooms just to vary the shot.
- **Micro Crossfades & Room Tone:**
  Apply `15–30ms` audio edge fades at every cut (and keep consistent room tone) to eliminate digital clicks and harsh "vacuum" silence drops between sentences.

---

## 2. Guiding the Viewer's Eye (Screencasts & UI)

- **Narrated graphics.** Follow the [Framework graphics language](../hyperframes-graphics/SKILL.md) for title slides and illustrations. When the speaker selects an option and explores it further, keep the selected item visible and build on it through the last spoken example. Return to the camera at the end of the thought.
- **Slow Creep (Micro Push-In):**
  On a sustained full-screen talking-head shot, a gradual push from `100% → 105%` over `5–10s` can emphasize a key point. Hold the final framing through the next trim.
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
| **Camera framing** | Keep PiP at `"zoom": 1.0`. On `talking_head`, carry the same zoom through ordinary cuts and change it only to hide a distracting jump. |
| **Lead room** | Match `brand.json` `pip.corner` (`bottom-left` when gaze points right) |
| **Pattern interrupt** | Rotate `layout` (`talking_head`, `pip`, `screen_only`, `split`) every 15–45s |
| **Speed-ramp** | Set `"speed": 1.5`–`2.0` on long `[SILENT_ACTION]` UI demos instead of cutting |
| **Micro audio fades** | `brand.json` `audio.cut_fade_ms`: `15–30` |
| **Radio cut** | Edit `work/takes_packed.md` + `work/words.json` to 0 mid-word clips before rendering |
| **Bento zero-crop capture** | Record screen in `4:3` (`1440×1080` @ 1× or `2880×2160` @ 2×) for `74/26`–`75/25` splits |
