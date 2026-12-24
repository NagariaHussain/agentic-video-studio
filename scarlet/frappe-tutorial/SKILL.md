---
name: frappe-tutorial
description: "Frappe-styled screencast + talking-head tutorial workflow using @frappe-ui: switches between talking head, PiP, and screen-only, preserves silent on-screen coding/demos via speed ramps, cleans audio to -14 LUFS, and adds restrained Frappe UI intro and explainer cards."
category: Getting started
---

# Frappe Screencast & Talking-Head Tutorial Edit

Run this workflow with the `@frappe-ui` style active, chaining passes in order:
1. Sync check + `/dialogue-pass` (keep camera, mic, and screen locked; trim retakes and static dead air while protecting every visual step).
2. `/speed-through-waits` — **CRITICAL:** whenever the speaker goes silent while typing, running a terminal build, scrolling code, or showing UI progress (`screen_motion`), NEVER cut it out. Speed-ramp it cleanly (1.5x–2.5x so waits resolve in ~2–4s) and return to 1x right before the result lands or speech resumes.
3. `/clean-up-audio` then `/even-levels` targeting **-14 LUFS** and peaks ≤ **-1 dBTP** (leave screen recording audio out of voice cleanup).
4. `/frame-screen` — alternate intentionally between:
   - **Full-screen talking head** for the intro hook, conceptual insights, and conclusion (subtle `/punch-in` only on standalone full-screen camera stretches).
   - **Screen + rounded bottom-right camera inset (`PiP`)** for live walkthroughs (move or hide inset to `screen_only` whenever code/buttons sit under the bottom-right corner).
5. `/motion-graphics` using `@frappe-ui`:
   - Clean Frappe UI intro card (`gfx_frappe_intro`) at the start.
   - Restrained 3-step explainer card (`gfx_frappe_explainer`) ONLY at genuine conceptual transitions (never filler cards that just repeat spoken words).
   - Transparent lower-third (`gfx_frappe_lower_third`) anchored to key tool/concept mentions, checked with `keepClear` so it never covers the speaker's face, mic, or active UI.
6. `/add-captions` when requested, using `@frappe-ui` charcoal pill captions kept clear of bottom terminal panels.

## Final Verification Before Handback
- Confirm ZERO silent screen demos were cut out (`screen_motion` preserved or smoothly speed-ramped).
- Confirm audio loudness is within ±1.5 LUFS of -14 LUFS with zero pops at cuts (2-frame audio crossfades).
- Confirm all graphics follow Frappe UI Espresso 2.0 surfaces (`#FFFFFF` / `#F8F8F8` / `#0F0F0F` / `#E2E2E2`), Inter typography, and remain legible on mobile.
