---
name: editing-storytelling
description: Use for every video edit, revision, and editorial review in this studio. Covers story continuity, dialogue cuts, screen demos, agent wait times, PiP framing, and playback review.
---

# Video Editing & Storytelling Craft Skill

**Required for every edit, including feedback fixes.** Apply these decisions when choosing takes and check them again in the rendered video. Use [screencast-editor](../screencast-editor/SKILL.md) for the EDL, silent-action guard, and versioned review workflow.

## Before cutting, protect the story

1. **Keep the reason for the demo.** For each substantial omission of speech, briefly summarize what would disappear in the edit notes. Check the discarded takes for a unique motivation, comparison, or discovery. Keep the shortest complete setup that explains the next action. The comparison with designing in Figma explains why the presenter wants an agent to generate multiple variants.
2. **Keep transitions and promises.** Preserve short lines such as “We’ll come back to this when we build our own prototype” when they explain a detour. Check that the return survives the edit. If a new section opens with “this one” or “let’s go back”, make sure viewers know what it refers to.
3. **Finish each thought.** Read the sentences on both sides of a join together. Keep both options in “either … or …”, the reason after “because”, and the explanation after a feature is named. A clean audio splice can still leave a sentence or idea unfinished.
4. **Keep discoveries and judgment.** Trim repeated attempts while preserving the observation that prompted a closer look, what surprised the presenter, and why a result worked or failed.

## Editing an agent walkthrough

- Show the prompt and the start of execution. Keep meaningful progress, the usable result, and the presenter’s evaluation. Preserve steps the viewer needs to reproduce or understand the outcome.
- Inspect screen activity during waits. Distinguish a real tool call or UI change from unrelated work, desktop swipes, and private windows. Cut incidental activity after review. If the narration matters, cover it with the presenter or a relevant view. Check app switches for brief exposures even during speech.
- When a long wait would make completion feel instantaneous, signal the time skip with a short [interlude](../hyperframes-graphics/SKILL.md). A routine page load usually needs only a direct cut.

---

## 1. Hiding & Smoothing Cuts

- **Full-screen talking head.** Default to straight cuts at the same framing. Watch the join at normal speed. Reserve a punch-in or punch-out for an obvious, distracting jump in posture or position. Hold the new framing through subsequent trims. Never alternate zoom automatically.
  - Review the surrounding ten seconds. If the shot goes wide → tight → wide or the reverse in that span, remove the quick reversal. Keep only the change that helps the most abrupt cut. A layout switch already provides a visual change.
- **PiP face camera.** Keep the same crop and `zoom: 1.0` across all PiP cuts, including mirrored right-side placements. Never punch in or out inside the card. You can still animate the whole card on entry and exit and zoom the screen independently to show UI details.
- **Lead Room / Eyeline Placement & Flipped Right-Side PiP Pattern:**
  Position the talking-head PiP or split pane so the speaker's gaze looks **inward toward the screen UI**, never off the outer edge of the frame (e.g., if the speaker looks right toward their monitor, place PiP on the **bottom-left** so their eyes point into the content).
  - **PiP by Default (`screen_only` is the minority):** Keep PiP visible through the majority of screen demonstrations to maintain audience connection; switch to `screen_only` sparingly when dense UI requires full-canvas visibility (e.g., mobile preview / full-page details), then return to PiP.
  - **Check every app or view switch.** Look ahead to where the next prompt, pasted text, selection, or result will appear. If the card covers the left side, move it to the bottom-right and mirror only the camera with `hflip`. When both lower corners contain important text, try a clear upper corner. Keep the gaze inward and return to the default when clear.
  - **Bring the presenter back.** During a read-aloud, keep the relevant text visible with PiP whenever it fits. Review long screen-only passages and restore the camera as soon as the dense interaction ends, even within the same demo.
  - **Animated PiP Transitions:** Ease the PiP card smoothly in and out (fast `ease-out` entrance / exit, ~220–280ms) rather than hard-popping it in and out of existence.
- **Dialogue cleanup.** Trim redundant “right?”, stray “yeah” or “yup”, and abandoned starts when the splice is clean. Shorten stalls after “because”, “and”, or “so” while keeping the continuation and a natural breath. Retain deliberate pauses and meaningful reactions.
- **Separate audio from picture.** If useful screen action coincides with a bird call or throat noise during a speech-free interval, attenuate or mute just that interval with short fades. Preserve the action and listen for clipped speech or a sudden drop in room tone.
- **Default Slow Fade-to-Black Outro:**
  Always conclude the final cut with a slow, deliberate fade-to-black (1.2–1.5s video + audio fade-out) as the channel default outro.
- **J-Cuts & L-Cuts (Split Edits):**
  Offset audio and video boundaries by `0.3–0.6s` on major scene changes so cuts feel invisible:
  - **J-Cut:** Start the *next* clip's audio slightly before the visual cuts (e.g., hear *"Let's look at the prototype"* on talking-head, cut to screen right on *"prototype"*).
  - **L-Cut:** Let the *previous* clip's audio trail briefly over the new shot (great for lingering on a UI reaction or smile while entering the next beat).
- **Click to result.** Show the click, then cut to the first usable state the presenter actually demonstrates. Skip blank frames, loading flashes, or a transient theme unless the transition itself teaches something. Let the last words carry over the result, or stay on the presenter during useful narration until the UI is ready.
- **Pattern Interrupts:**
  When attention shifts, follow the subject with a layout change, an explainer card, or a closer view of the code. Avoid camera zooms just to vary the shot.
- **Micro Crossfades & Room Tone:**
  Apply `15–30ms` audio edge fades at every cut (and keep consistent room tone) to eliminate digital clicks and harsh "vacuum" silence drops between sentences.

---

## 2. Guiding the Viewer's Eye (Screencasts & UI)

- **Show the subject as it is introduced.** Switch to the website, component, or control when the presenter starts demonstrating it. Keep it visible through the explanation and the resulting UI change.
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
- **Listen without the picture.** Play the edited dialogue at normal speed. If a reference, transition, or conclusion feels unearned, check the omitted source before tightening further. Listen again to the rendered joins for missing syllables or stray words from adjacent takes.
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
| **Layout changes** | Follow the subject and restore PiP when the active UI is clear. |
| **Speed-ramp** | Set `"speed": 1.5`–`2.0` on long `[SILENT_ACTION]` UI demos instead of cutting |
| **Micro audio fades** | `brand.json` `audio.cut_fade_ms`: `15–30` |
| **Dialogue** | Use the source transcript to set EDL boundaries. Check for clipped words and complete unwanted words at both edges. |
| **Bento zero-crop capture** | Record screen in `4:3` (`1440×1080` @ 1× or `2880×2160` @ 2×) for `74/26`–`75/25` splits |
