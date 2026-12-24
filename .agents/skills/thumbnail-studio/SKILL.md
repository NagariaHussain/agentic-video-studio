---
name: thumbnail-studio
description: Hybrid YouTube thumbnail workflow avoiding "AI slop" — sharp talking-head frame extraction, contact-sheet review, HyperFrames HTML compositing, and 200px smartphone safe-zone QA.
---

# Thumbnail Studio Skill

## Philosophy: Authentic Hybrid Compositing (No AI Slop)
Never ship a raw one-shot AI-generated face or fake UI. Use real extracted frames from the actual video + crisp typography + clean brand framing.

## Workflow
1. **Extract & Score Candidates:** Run `uv run python scripts/thumbnails.py` to sample 18 frames from the talking-head camera, rank them by Laplacian sharpness, and render `work/thumbs/candidates_sheet.png`.
2. **Pick the Best Expression:** Visually inspect `work/thumbs/candidates_sheet.png` and set `thumbnail.candidate_timestamp_sec` (and optional `screen_timestamp_sec`) in `work/edl.json`.
3. **Craft Punchy Packaging (3–4 Words Max):**
   - Set `thumbnail.headline` (3–4 high-contrast words complementing—not repeating—the video title), `subline`, and `badge` in `work/edl.json`.
   - Re-run `uv run python scripts/thumbnails.py`.
4. **Inspect Safe Zones & Smartphone Readability:**
   - Visually inspect `output/thumbnail_qa.png`.
   - Confirm ZERO critical text/face sits inside the bottom-right YouTube duration badge box (`x > 1085, y > 608`).
   - Confirm the headline and subject read clearly in the **200px wide** light and dark mobile feed previews.
5. **A/B Testing:** Generate 2–3 distinct headline/frame variants (e.g. `output/thumb_v1.png`, `output/thumb_v2.png`) and test with YouTube's native Test & Compare (optimizing for watch time).
